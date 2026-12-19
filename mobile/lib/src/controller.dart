import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'api.dart';
import 'models.dart';
import 'notifier.dart';
import 'platform.dart';
import 'push.dart';

/// Inserts [m] keeping the list sorted by id, newest first; ignores duplicates.
List<StoredMessage> mergeNewest(List<StoredMessage> list, StoredMessage m) {
  if (list.any((x) => x.id == m.id)) return list;
  return [...list, m]..sort((a, b) => b.id.compareTo(a.id));
}

/// The chat open on screen: its messages in one folder, newest first.
class ChatThread {
  ChatThread(this.conversation, this.view);

  Conversation conversation;
  final Folder view;
  List<StoredMessage> messages = const [];
  bool loading = true;
  bool hasOlder = false;
  bool loadingOlder = false;

  /// Why the last reply could not be sent.
  String? replyError;

  bool get canReply => view == Folder.inbox && conversation.canReply;

  bool holds(StoredMessage m) => m.network == conversation.network && m.chatId == conversation.chatId;
}

/// App state: chats in the inbox and hidden folder, the open chat, contacts with their policies, and settings.
class InboxController extends ChangeNotifier {
  InboxController(this.api, {Notifier? notifier, PushService? push})
      : notifier = notifier ?? defaultNotifier(),
        push = push ?? defaultPush();

  /// This phone's push notifications (Android).
  final PushService push;
  PushStatus pushStatus = PushStatus.none;

  /// The token this phone registered with the server, to remove on signing out.
  String? _pushToken;
  bool _pushTried = false;

  /// Registers this phone for push, if the platform and the server have it (not in a read-only view).
  Future<void> setUpPush() async {
    if (!push.supported || readOnly) return;
    pushStatus = PushStatus.starting;
    _notify();
    try {
      final config = await api.pushConfig();
      if (config == null) {
        pushStatus = PushStatus.serverOff;
      } else if (!await push.askPermission()) {
        pushStatus = PushStatus.blocked;
      } else {
        final token = await push.token(config);
        await api.addPushToken(token);
        _pushToken = token;
        pushStatus = PushStatus.on;
      }
    } catch (_) {
      pushStatus = PushStatus.failed;
    }
    _notify();
  }

  /// Shows what the server says deserves a notification (each chat's "Notify" setting).
  final Notifier notifier;

  /// Messages per request; a shorter page means the chat has nothing older.
  static const pageSize = 50;

  final SieveApi api;

  /// The super account is looking at this account: everything can be seen, nothing changed.
  bool get readOnly => account?.readOnly ?? false;

  List<Conversation> inboxChats = const [];
  List<Conversation> hiddenChats = const [];

  /// How many messages wait in the hidden folder.
  int get hiddenCount => hiddenChats.fold(0, (n, c) => n + c.count);

  /// The chat open on screen, if any.
  ChatThread? thread;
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
        api.conversations(),
        api.conversations(view: Folder.hidden),
        api.senders(),
        api.rules(),
        api.settings(),
        api.chats(),
        api.me(),
      ]);
      inboxChats = r[0] as List<Conversation>;
      hiddenChats = r[1] as List<Conversation>;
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
    final token = _pushToken;
    if (token != null) {
      _pushToken = null;
      try {
        await api.removePushToken(token);
        await push.deleteToken();
      } catch (_) {}
    }
    try {
      await api.logout();
    } catch (_) {}
  }

  /// Opens [c] from [view]: loads its latest messages and, in the inbox, marks them read.
  Future<void> openChat(Conversation c, Folder view) async {
    final t = ChatThread(c, view);
    thread = t;
    _notify();
    final page = await _guard(() => api.chatMessages(c.network, c.chatId, view: view, limit: pageSize));
    if (!identical(thread, t)) return; // closed or replaced meanwhile
    t.loading = false;
    if (page != null) {
      t.messages = page;
      t.hasOlder = page.length >= pageSize;
    }
    await _markRead(t);
    _notify();
  }

  void closeChat() {
    thread = null;
    _notify();
  }

  /// Loads the open chat's next page of older messages.
  Future<void> loadOlderInChat() async {
    final t = thread;
    if (t == null || t.messages.isEmpty || !t.hasOlder || t.loadingOlder) return;
    t.loadingOlder = true;
    _notify();
    final c = t.conversation;
    final older =
        await _guard(() => api.chatMessages(c.network, c.chatId, view: t.view, before: t.messages.last.id, limit: pageSize));
    t.loadingOlder = false;
    if (older != null) {
      t.hasOlder = older.length >= pageSize;
      for (final m in older) {
        t.messages = mergeNewest(t.messages, m);
      }
    }
    _notify();
  }

  /// In the inbox, the open chat counts as read up to its newest message (not from a read-only view).
  Future<void> _markRead(ChatThread t) async {
    if (t.view != Folder.inbox || readOnly || t.messages.isEmpty) return;
    final c = t.conversation;
    final newest = t.messages.first.id;
    inboxChats = [for (final x in inboxChats) _same(x, c) ? x.copyWith(unread: 0) : x];
    try {
      await api.markRead(c.network, c.chatId, newest);
    } catch (_) {
      // Best effort: the unread count comes back on the next refresh.
    }
  }

  static bool _same(Conversation a, Conversation b) => a.network == b.network && a.chatId == b.chatId;

  /// Puts [m] at the top of its folder's chat list (a new chat if needed).
  void _upsertChat(StoredMessage m, {required bool unread}) {
    final list = m.isHidden ? hiddenChats : inboxChats;
    Conversation? found;
    for (final c in list) {
      if (c.network == m.network && c.chatId == m.chatId) found = c;
    }
    if (found != null && found.last.id >= m.id) return; // already counted
    final updated = found == null
        ? Conversation(network: m.network, chatId: m.chatId, chatName: m.chatName, last: m, count: 1, unread: unread ? 1 : 0)
        : found.copyWith(last: m, count: found.count + 1, unread: found.unread + (unread ? 1 : 0));
    final rest = list.where((c) => !(c.network == m.network && c.chatId == m.chatId));
    if (m.isHidden) {
      hiddenChats = [updated, ...rest];
    } else {
      inboxChats = [updated, ...rest];
    }
  }

  /// A message arrived (live) or was sent: update its chat, and the open chat if it is that one.
  Future<void> _arrived(StoredMessage m) async {
    final t = thread;
    final inOpen = t != null && t.holds(m) && (t.view == Folder.hidden) == m.isHidden;
    _upsertChat(m, unread: !m.isOutgoing && !m.isHidden && !inOpen);
    if (inOpen) {
      t.messages = mergeNewest(t.messages, m);
      t.conversation = (m.isHidden ? hiddenChats : inboxChats).first;
      if (!m.isOutgoing) await _markRead(t);
    }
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
      await api.showMessage(m.id);
      final t = thread;
      if (t != null) t.messages = t.messages.where((x) => x.id != m.id).toList();
      final r = await Future.wait([api.conversations(), api.conversations(view: Folder.hidden), api.rules()]);
      inboxChats = r[0] as List<Conversation>;
      hiddenChats = r[1] as List<Conversation>;
      rules = r[2] as List<Rule>;
    });
    _notify();
  }

  /// Sends [text] into the open chat, as the user. Returns null when sent, otherwise what went wrong
  /// (also kept in the thread's `replyError`).
  Future<String?> sendInChat(String text) async {
    final t = thread;
    if (t == null || !t.canReply || readOnly) return 'This chat cannot be answered from here';
    final to = t.messages.isNotEmpty ? t.messages.first : t.conversation.last;
    StoredMessage? sent;
    var ok = false;
    await _guard(() async {
      sent = await api.reply(to.id, text);
      ok = true;
    });
    t.replyError = ok ? null : error;
    error = null; // shown under the reply box, not as a banner
    if (sent != null) await _arrived(sent!);
    _notify();
    return t.replyError;
  }

  Future<void> saveSettings(Settings s) async {
    await _guard(() async {
      await api.putSettings(s);
      settings = s;
    });
    _notify();
  }

  /// Sets how the AI treats [c] (each message, or a summary every 1, 2 or 4 hours) and when it notifies.
  Future<void> setChatSettings(Conversation c, {int? digestHours, NotifyLevel? notify}) async {
    final next = c.copyWith(digestHours: digestHours, notify: notify);
    var ok = false;
    await _guard(() async {
      await api.putChatSettings(next.settings);
      ok = true;
    });
    if (ok) {
      _replaceChat(c.network, c.chatId, (x) => x.copyWith(digestHours: next.digestHours, notify: next.notify));
    }
    _notify();
  }

  /// Applies [change] to the chat wherever it is listed, and to the open chat.
  void _replaceChat(String network, String chatId, Conversation Function(Conversation) change) {
    bool same(Conversation x) => x.network == network && x.chatId == chatId;
    inboxChats = [for (final x in inboxChats) same(x) ? change(x) : x];
    hiddenChats = [for (final x in hiddenChats) same(x) ? change(x) : x];
    final t = thread;
    if (t != null && same(t.conversation)) t.conversation = change(t.conversation);
  }

  Conversation? _chatOf(String network, String chatId) {
    for (final c in [...inboxChats, ...hiddenChats]) {
      if (c.network == network && c.chatId == chatId) return c;
    }
    return null;
  }

  /// A live event: a message (its chat moves up) or a group's summary (shown on the chat); either may notify.
  Future<void> _event(LiveEvent e) async {
    final m = e.message;
    final d = e.digest;
    if (m != null) {
      await _arrived(m);
    } else if (d != null) {
      _replaceChat(d.network, d.chatId, (x) => x.copyWith(digest: d));
    }
    if (!e.notify || readOnly || !notifier.enabled) return;
    final network = m?.network ?? d!.network;
    final chatId = m?.chatId ?? d!.chatId;
    final t = thread;
    if (m != null && t != null && t.holds(m)) return; // already on screen
    final label = _chatOf(network, chatId)?.label ?? m?.chatName ?? m?.senderLabel ?? chatId;
    if (m != null) {
      final group = _chatOf(network, chatId)?.isGroup ?? false;
      notifier.show(label, group ? '${m.senderLabel}: ${m.text}' : m.text);
    } else {
      notifier.show('$label: summary', d!.summary);
    }
  }

  /// Listens to the live stream until it ends or fails (errors propagate to the caller).
  Future<void> runLiveOnce() async {
    live = true;
    _notify();
    try {
      await for (final e in api.live()) {
        if (_disposed) break;
        await _event(e);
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
      if (!_pushTried && error == null) {
        _pushTried = true;
        unawaited(setUpPush());
      }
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
