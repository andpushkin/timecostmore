import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'api.dart';
import 'models.dart';
import 'notifier.dart';
import 'platform.dart';
import 'prefs.dart';
import 'push.dart';

/// Inserts [m] keeping the list sorted by id, newest first; ignores duplicates.
List<StoredMessage> mergeNewest(List<StoredMessage> list, StoredMessage m) {
  if (list.any((x) => x.id == m.id)) return list;
  return [...list, m]..sort((a, b) => b.id.compareTo(a.id));
}

/// The chat open on screen: all its messages (hidden ones too), newest first, and its summaries.
class ChatThread {
  ChatThread(this.conversation);

  Conversation conversation;
  List<StoredMessage> messages = const [];

  /// The chat's AI summaries, newest first.
  List<Digest> digests = const [];
  bool loading = true;
  bool hasOlder = false;
  bool loadingOlder = false;

  /// Why the last reply could not be sent.
  String? replyError;

  bool get canReply => conversation.canReply;

  bool holds(StoredMessage m) => m.network == conversation.network && m.chatId == conversation.chatId;
}

/// App state: the chats, the open chat, contacts with their policies, and settings.
class InboxController extends ChangeNotifier {
  InboxController(this.api, {Notifier? notifier, PushService? push, Prefs? prefs})
      : notifier = notifier ?? defaultNotifier(),
        push = push ?? defaultPush(),
        prefs = prefs ?? MemoryPrefs();

  /// Choices kept on this device: the chat list filters.
  final Prefs prefs;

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

  /// Attachments loaded lately (key: message id, "t" for the small picture), the least recent dropped first.
  final _media = <String, Future<MediaBytes>>{};
  static const _mediaKept = 150;

  /// A message's attachment ([thumb]: the small picture for the chat), fetched once while it stays in use.
  /// A failed load is forgotten, so the next look tries again.
  Future<MediaBytes> media(StoredMessage m, {bool thumb = false}) {
    final key = '${m.id}${thumb ? 't' : ''}';
    final hit = _media.remove(key);
    if (hit != null) return _media[key] = hit;
    final f = api.media(m.id, thumb: thumb);
    _media[key] = f;
    f.then((_) {}, onError: (_) {
      if (identical(_media[key], f)) _media.remove(key);
    });
    while (_media.length > _mediaKept) {
      _media.remove(_media.keys.first);
    }
    return f;
  }

  /// The super account is looking at this account: everything can be seen, nothing changed.
  bool get readOnly => account?.readOnly ?? false;

  /// Every chat: those with something visible first, then by how often they were opened this week and how recent
  /// they are ([Conversation.compare]).
  List<Conversation> conversations = const [];

  /// Chat list filters, picked on the main screen; none picked in a set means no limit. [networkFilter]: the
  /// networks to show; [groupFilter]: true for groups and channels, false for direct chats.
  final Set<String> networkFilter = {};
  final Set<bool> groupFilter = {};

  static const _filtersKey = 'chat_filters';
  static const _listWidthKey = 'chat_list_width';

  /// On wide screens, the chat list's width as the owner dragged it; null: automatic.
  double? listWidth;

  /// Keeps the chat list's width ([listWidth]; null goes back to automatic) for the next launches too.
  Future<void> setListWidth(double? width) async {
    listWidth = width;
    _notify();
    try {
      await prefs.write(_listWidthKey, width?.toStringAsFixed(1) ?? '');
    } catch (_) {
      // Best effort: the width still applies until the app is closed.
    }
  }

  /// The filters picked and the list width set last time, read once (before the first list shows).
  late final Future<void> _prefsLoaded = () async {
    try {
      listWidth = double.tryParse(await prefs.read(_listWidthKey) ?? '');
    } catch (_) {
      listWidth = null;
    }
    try {
      final saved = jsonDecode(await prefs.read(_filtersKey) ?? '{}') as Map<String, dynamic>;
      networkFilter.addAll((saved['networks'] as List? ?? const []).cast<String>());
      groupFilter.addAll((saved['groups'] as List? ?? const []).cast<bool>());
    } catch (_) {
      // Unreadable (or from another version): start without filters.
      networkFilter.clear();
      groupFilter.clear();
    }
  }();

  Future<void> _saveFilters() async {
    _notify();
    try {
      await prefs.write(_filtersKey, jsonEncode({'networks': networkFilter.toList(), 'groups': groupFilter.toList()}));
    } catch (_) {
      // Best effort: the filters still apply until the app is closed.
    }
  }

  bool passesFilters(Conversation c) =>
      (networkFilter.isEmpty || networkFilter.contains(c.network)) && (groupFilter.isEmpty || groupFilter.contains(c.isGroup));

  Future<void> toggleNetworkFilter(String network) {
    if (!networkFilter.remove(network)) networkFilter.add(network);
    return _saveFilters();
  }

  Future<void> toggleGroupFilter(bool group) {
    if (!groupFilter.remove(group)) groupFilter.add(group);
    return _saveFilters();
  }

  /// How many chats have unread messages.
  int get unreadChats => conversations.where((c) => c.unread > 0).length;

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
    await _prefsLoaded;
    await _guard(() async {
      final r = await Future.wait<Object>([
        api.conversations(view: Folder.all),
        api.senders(),
        api.rules(),
        api.settings(),
        api.chats(),
        api.me(),
      ]);
      conversations = r[0] as List<Conversation>;
      senders = r[1] as List<Sender>;
      rules = r[2] as List<Rule>;
      settings = r[3] as Settings;
      chats = r[4] as List<Chat>;
      account = r[5] as Account;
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

  /// Opens [c]: loads its latest messages (all of them, hidden ones too) and summaries, and marks it read.
  Future<void> openChat(Conversation c) async {
    final t = ChatThread(c);
    thread = t;
    _notify();
    final page = await _guard(() => api.chatMessages(c.network, c.chatId, view: Folder.all, limit: pageSize));
    List<Digest> digests = const [];
    try {
      digests = await api.digests(c.network, c.chatId);
    } catch (_) {
      // Summaries are extra: the messages show without them.
    }
    if (!identical(thread, t)) return; // closed or replaced meanwhile
    t.loading = false;
    t.digests = digests;
    if (page != null) {
      t.messages = page;
      t.hasOlder = page.length >= pageSize;
    }
    await _markRead(t);
    await _noteView(c);
    _notify();
  }

  /// Opening a chat counts toward its rank (not from a read-only view); it may move up the list.
  Future<void> _noteView(Conversation c) async {
    if (readOnly) return;
    try {
      final views = await api.noteView(c.network, c.chatId);
      conversations = [for (final x in conversations) _same(x, c) ? x.copyWith(views: views) : x]..sort(Conversation.compare);
    } catch (_) {
      // Best effort: the order comes back from the server on the next refresh.
    }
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
        await _guard(() => api.chatMessages(c.network, c.chatId, view: Folder.all, before: t.messages.last.id, limit: pageSize));
    t.loadingOlder = false;
    if (older != null) {
      t.hasOlder = older.length >= pageSize;
      for (final m in older) {
        t.messages = mergeNewest(t.messages, m);
      }
    }
    _notify();
  }

  /// The open chat counts as read up to its newest message (not from a read-only view).
  Future<void> _markRead(ChatThread t) async {
    if (readOnly || t.messages.isEmpty) return;
    final c = t.conversation;
    final newest = t.messages.first.id;
    conversations = [for (final x in conversations) _same(x, c) ? x.copyWith(unread: 0) : x];
    try {
      await api.markRead(c.network, c.chatId, newest);
    } catch (_) {
      // Best effort: the unread count comes back on the next refresh.
    }
  }

  static bool _same(Conversation a, Conversation b) => a.network == b.network && a.chatId == b.chatId;

  /// Counts [m] in its chat (a new chat if needed). A message to read becomes its chat's preview and places the
  /// chat by [Conversation.compare]; a hidden one only adds to the counts.
  void _upsertChat(StoredMessage m, {required bool unread}) {
    Conversation? found;
    for (final c in conversations) {
      if (c.network == m.network && c.chatId == m.chatId) found = c;
    }
    // Already counted (a hidden message in a chat previewing a visible one can't be told; it is rare).
    if (found != null && found.last.id >= m.id && (!m.isHidden || found.last.isHidden)) return;
    final hidden = m.isHidden ? 1 : 0;
    final rest = conversations.where((c) => !(c.network == m.network && c.chatId == m.chatId)).toList();
    if (found == null) {
      final chat = Conversation(
          network: m.network, chatId: m.chatId, chatName: m.chatName, last: m, count: 1, hidden: hidden, unread: unread ? 1 : 0);
      conversations = [...rest, chat]..sort(Conversation.compare);
    } else if (m.isHidden && !found.last.isHidden) {
      final chat = found.copyWith(count: found.count + 1, hidden: found.hidden + 1);
      conversations = [for (final c in conversations) identical(c, found) ? chat : c];
    } else {
      final chat = found.copyWith(last: m, count: found.count + 1, hidden: found.hidden + hidden, unread: found.unread + (unread ? 1 : 0));
      conversations = [chat, ...rest]..sort(Conversation.compare);
    }
  }

  /// A message arrived (live) or was sent: update its chat, and the open chat if it is that one.
  Future<void> _arrived(StoredMessage m) async {
    final t = thread;
    final inOpen = t != null && t.holds(m);
    _upsertChat(m, unread: !m.isOutgoing && !m.isHidden && !inOpen);
    if (inOpen) {
      t.messages = mergeNewest(t.messages, m);
      t.conversation = _chatOf(m.network, m.chatId) ?? t.conversation;
      if (!m.isOutgoing && !m.isHidden) await _markRead(t);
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

  /// "Always show this sender": allow rule, and this message is no longer hidden (it stays where it is).
  Future<void> alwaysShow(StoredMessage m) async {
    await _guard(() async {
      await api.putRule(Rule(
          scope: Scope.sender, network: m.network, key: m.senderId, policy: Policy.allow, label: m.senderLabel));
      final shown = await api.showMessage(m.id) ?? m.withVerdict('shown');
      final t = thread;
      if (t != null) t.messages = [for (final x in t.messages) x.id == m.id ? shown : x];
      final r = await Future.wait([api.conversations(view: Folder.all), api.rules()]);
      conversations = r[0] as List<Conversation>;
      rules = r[1] as List<Rule>;
      if (t != null) t.conversation = _chatOf(t.conversation.network, t.conversation.chatId) ?? t.conversation;
    });
    _notify();
  }

  /// Sends [text] into the open chat, as the user. Returns null when sent, otherwise what went wrong
  /// (also kept in the thread's `replyError`).
  Future<String?> sendInChat(String text) async {
    final t = thread;
    if (t == null || !t.canReply || readOnly) return 'This chat cannot be answered from here';
    // Anchored to the newest message the user can see (a hidden one may be folded away).
    final to = t.messages.firstWhere((m) => !m.isHidden, orElse: () => t.messages.isNotEmpty ? t.messages.first : t.conversation.last);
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

  /// Sets how the AI treats [c] (each message, or a summary after an hour of quiet, within 1, 2 or 4 hours) and
  /// when it notifies.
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
    conversations = [for (final x in conversations) same(x) ? change(x) : x];
    final t = thread;
    if (t != null && same(t.conversation)) t.conversation = change(t.conversation);
  }

  Conversation? _chatOf(String network, String chatId) {
    for (final c in conversations) {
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
      final t = thread;
      if (t != null && t.conversation.network == d.network && t.conversation.chatId == d.chatId && !t.digests.any((x) => x.id == d.id)) {
        t.digests = [d, ...t.digests];
      }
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
