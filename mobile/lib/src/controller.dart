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

  /// Messages per request; a shorter page means the folder has nothing older.
  static const pageSize = 50;

  final SieveApi api;

  final _older = <Folder, bool>{};
  final _loadingOlder = <Folder>{};

  /// The super account is looking at this account: everything can be seen, nothing changed.
  bool get readOnly => account?.readOnly ?? false;

  /// The server may have older messages in [view] than the ones loaded.
  bool hasOlder(Folder view) => _older[view] ?? false;

  /// Older messages of [view] are being fetched.
  bool loadingOlder(Folder view) => _loadingOlder.contains(view);

  List<StoredMessage> inbox = const [];
  List<StoredMessage> hidden = const [];
  List<Sender> senders = const [];
  List<Chat> chats = const [];
  List<Rule> rules = const [];
  List<ContactPrompt> prompts = const [];
  List<Network> networks = const [];
  Account? account;
  Settings? settings;

  /// Why networks couldn't be loaded (the inbox still works without them).
  String? networksError;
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
      error = 'Your session has ended. Please sign in again.';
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
        api.messages(limit: pageSize),
        api.messages(view: Folder.hidden, limit: pageSize),
        api.senders(),
        api.rules(),
        api.settings(),
        api.chats(),
        api.me(),
      ]);
      inbox = r[0] as List<StoredMessage>;
      hidden = r[1] as List<StoredMessage>;
      _older[Folder.inbox] = inbox.length >= pageSize;
      _older[Folder.hidden] = hidden.length >= pageSize;
      senders = r[2] as List<Sender>;
      rules = r[3] as List<Rule>;
      settings = r[4] as Settings;
      chats = r[5] as List<Chat>;
      account = r[6] as Account;
    });
    if (!unauthorized) await _loadPrompts();
    if (!unauthorized) await loadNetworks();
    loading = false;
    _notify();
  }

  /// Contact prompts are extra: a server without them (older) still gives everything else.
  Future<void> _loadPrompts() async {
    try {
      prompts = await api.prompts();
    } catch (_) {
      prompts = const [];
    }
  }

  /// The AI prompt for one sender ([Scope.sender], key = sender id) or chat ([Scope.chat], key = chat id).
  String? promptFor(Scope scope, String network, String key) {
    for (final p in prompts) {
      if (p.scope == scope && p.network == network && p.key == key) return p.instructions;
    }
    return null;
  }

  /// Sets (or with an empty text, removes) one sender's or chat's AI prompt.
  Future<void> setPrompt(Scope scope, String network, String key, String instructions) async {
    await _guard(() async {
      await api.putPrompt(ContactPrompt(scope: scope, network: network, key: key, instructions: instructions.trim()));
      prompts = await api.prompts();
    });
    _notify();
  }

  /// Networks come from the bridges, which may be slow or down: failures don't touch [error].
  Future<void> loadNetworks() async {
    try {
      networks = await api.networks();
      networksError = null;
    } on UnauthorizedException {
      unauthorized = true;
    } on ApiException catch (e) {
      networksError = e.message;
    } catch (e) {
      networksError = 'Could not reach the server ($e)';
    }
    _notify();
  }

  /// Whether any network (WhatsApp, Telegram, …) is connected.
  bool get anyConnected => networks.any((n) => n.connected);

  /// Disconnects one connected account of [network].
  Future<void> disconnect(Network network, String loginId) async {
    await _guard(() => api.logoutNetwork(network.network, loginId));
    await loadNetworks();
  }

  /// The explicit rule for this chat, or null when the default policy applies.
  Policy? policyForChat(Chat c) {
    for (final r in rules) {
      if (r.scope == Scope.chat && r.network == c.network && r.key == c.chatId) return r.policy;
    }
    return null;
  }

  /// Sets (or with null, removes) the chat's rule. Sender rules still win over chat rules.
  Future<void> setChatPolicy(Chat c, Policy? policy) async {
    await _guard(() async {
      if (policy == null) {
        await api.deleteRule(Scope.chat, c.network, c.chatId);
      } else {
        await api.putRule(Rule(scope: Scope.chat, network: c.network, key: c.chatId, policy: policy, label: c.label));
      }
      rules = await api.rules();
    });
    _notify();
  }

  /// A new forwarder token for POST /v1/ingest (the previous one stops working). Null on failure.
  Future<String?> newForwarderToken() async {
    final t = await _guard(api.rotateIngestToken);
    _notify();
    return t;
  }

  /// Ends this session on the server (best effort: the app forgets the token either way).
  Future<void> signOut() async {
    try {
      await api.logout();
    } catch (_) {}
  }

  /// Loads the next page of older messages for [view].
  Future<void> loadMore(Folder view) async {
    final current = view == Folder.inbox ? inbox : hidden;
    if (current.isEmpty || !hasOlder(view) || loadingOlder(view)) return;
    _loadingOlder.add(view);
    _notify();
    final older = await _guard(() => api.messages(view: view, before: current.last.id, limit: pageSize));
    _loadingOlder.remove(view);
    if (older == null) return _notify(); // the error banner says why; the button stays to try again
    _older[view] = older.length >= pageSize;
    var merged = view == Folder.inbox ? inbox : hidden;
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

  /// Sends a reply to [m]'s chat. Returns null when sent, otherwise what went wrong.
  Future<String?> reply(StoredMessage m, String text) async {
    var sent = false;
    await _guard(() async {
      await api.reply(m.id, text);
      sent = true;
    });
    final failure = sent ? null : error;
    error = null; // shown in the reply dialog, not as a banner
    _notify();
    return failure;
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
