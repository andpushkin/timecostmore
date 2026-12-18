import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'api.dart';
import 'models.dart';

/// Inserts [m] keeping the list sorted by id, newest first; ignores duplicates.
List<StoredMessage> mergeNewest(List<StoredMessage> list, StoredMessage m) {
  if (list.any((x) => x.id == m.id)) return list;
  return [...list, m]..sort((a, b) => b.id.compareTo(a.id));
}

/// App state: the inbox, hidden folder, contacts with their policies, and settings.
class InboxController extends ChangeNotifier {
  InboxController(this.api);

  final SieveApi api;

  List<StoredMessage> inbox = const [];
  List<StoredMessage> hidden = const [];
  List<Sender> senders = const [];
  List<Rule> rules = const [];
  Settings? settings;
  String? error;
  bool unauthorized = false;
  bool live = false;
  bool loading = false;

  bool _disposed = false;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  Future<T?> _guard<T>(Future<T> Function() action) async {
    try {
      final r = await action();
      error = null;
      unauthorized = false;
      return r;
    } on UnauthorizedException {
      error = 'The server rejected the API token. Check it in Settings.';
      unauthorized = true;
    } on ApiException catch (e) {
      error = 'Server error: ${e.message}';
    } catch (e) {
      error = 'Could not reach the server ($e)';
    }
    return null;
  }

  Future<void> refresh() async {
    loading = true;
    _notify();
    await _guard(() async {
      final r = await Future.wait<Object>([
        api.messages(),
        api.messages(view: Folder.hidden),
        api.senders(),
        api.rules(),
        api.settings(),
      ]);
      inbox = r[0] as List<StoredMessage>;
      hidden = r[1] as List<StoredMessage>;
      senders = r[2] as List<Sender>;
      rules = r[3] as List<Rule>;
      settings = r[4] as Settings;
    });
    loading = false;
    _notify();
  }

  /// Loads the next page of older messages for [view].
  Future<void> loadMore(Folder view) async {
    final current = view == Folder.inbox ? inbox : hidden;
    if (current.isEmpty) return;
    final older = await _guard(() => api.messages(view: view, before: current.last.id));
    if (older == null || older.isEmpty) return;
    var merged = current;
    for (final m in older) {
      merged = mergeNewest(merged, m);
    }
    if (view == Folder.inbox) {
      inbox = merged;
    } else {
      hidden = merged;
    }
    _notify();
  }

  /// The explicit rule for this sender, or null when the default policy applies.
  Policy? policyFor(Sender s) {
    for (final r in rules) {
      if (r.scope == Scope.sender && r.network == s.network && r.key == s.senderId) return r.policy;
    }
    return null;
  }

  /// Sets (or with null, removes) the sender's rule.
  Future<void> setSenderPolicy(Sender s, Policy? policy) async {
    await _guard(() async {
      if (policy == null) {
        await api.deleteRule(Scope.sender, s.network, s.senderId);
      } else {
        await api.putRule(Rule(scope: Scope.sender, network: s.network, key: s.senderId, policy: policy, label: s.label));
      }
      rules = await api.rules();
    });
    _notify();
  }

  /// "Always show this sender": allow rule + move this message to the inbox.
  Future<void> alwaysShow(StoredMessage m) async {
    await _guard(() async {
      await api.putRule(Rule(
          scope: Scope.sender, network: m.network, key: m.senderId, policy: Policy.allow, label: m.senderLabel));
      final shown = await api.showMessage(m.id) ?? m.withVerdict('shown');
      hidden = hidden.where((x) => x.id != m.id).toList();
      inbox = mergeNewest(inbox, shown);
      rules = await api.rules();
    });
    _notify();
  }

  Future<void> saveSettings(Settings s) async {
    await _guard(() async {
      await api.putSettings(s);
      settings = s;
    });
    _notify();
  }

  /// Listens to the live stream until it ends or fails (errors propagate to the caller).
  Future<void> runLiveOnce() async {
    live = true;
    _notify();
    try {
      await for (final m in api.live()) {
        if (_disposed) break;
        if (!m.isHidden) {
          inbox = mergeNewest(inbox, m);
          hidden = hidden.where((x) => x.id != m.id).toList();
        }
        _notify();
      }
    } finally {
      live = false;
      _notify();
    }
  }

  /// Keeps a live connection while the controller exists, reconnecting with backoff (1 s → 60 s)
  /// and re-fetching on each reconnect so nothing missed while offline is lost.
  Future<void> keepLive() async {
    var backoff = 1;
    while (!_disposed) {
      await refresh();
      if (unauthorized || _disposed) return;
      try {
        await runLiveOnce();
        backoff = 1;
      } catch (_) {
        // Connection dropped; retry below.
      }
      if (_disposed) return;
      await Future<void>.delayed(Duration(seconds: backoff));
      backoff = min(backoff * 2, 60);
    }
  }

  @override
  void dispose() {
    _disposed = true;
    api.close();
    super.dispose();
  }
}
