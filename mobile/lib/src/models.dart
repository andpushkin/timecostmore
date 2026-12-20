/// Wire types of the sieve backend API (snake_case JSON).
library;

import 'dart:typed_data';

enum Policy { allow, ai, block }

enum Scope { sender, chat }

/// Which messages a list shows: the inbox, the hidden ones, or all of them (a chat as it really is).
enum Folder { inbox, hidden, all }

/// How pressing something is, as the AI judges it.
enum Urgency { low, medium, high }

/// When a chat may notify: every message, from an urgency up, or never.
enum NotifyLevel {
  all('Every message'),
  medium('Medium and high urgency'),
  high('High urgency only'),
  never('Never');

  const NotifyLevel(this.label);
  final String label;

  /// Whether something of [urgency] notifies; unrated messages count as medium.
  bool allows(Urgency? urgency) {
    final u = urgency ?? Urgency.medium;
    return switch (this) {
      NotifyLevel.all => true,
      NotifyLevel.medium => u.index >= Urgency.medium.index,
      NotifyLevel.high => u == Urgency.high,
      NotifyLevel.never => false,
    };
  }
}

/// How often a chat is summarized instead of checking each message (0 = check each message).
const digestHourChoices = [0, 1, 2, 4];

Urgency? _urgency(Object? v) => v is String ? Urgency.values.asNameMap()[v] : null;

/// The AI's summary of a stretch of a group chat.
class Digest {
  const Digest({
    required this.id,
    required this.network,
    required this.chatId,
    required this.summary,
    required this.urgency,
    this.fromId = 0,
    required this.toId,
    this.count = 0,
    required this.createdAt,
  });

  final int id;
  final String network;
  final String chatId;
  final String summary;
  final Urgency urgency;

  /// The oldest (0: not known) and newest message it covers, and how many it covers (0: not known).
  final int fromId;
  final int toId;
  final int count;
  final int createdAt;

  DateTime get createdTime => DateTime.fromMillisecondsSinceEpoch(createdAt);

  factory Digest.fromJson(Map<String, dynamic> j) => Digest(
        id: j['id'] as int,
        network: j['network'] as String,
        chatId: j['chat_id'] as String,
        summary: j['summary'] as String,
        urgency: _urgency(j['urgency']) ?? Urgency.low,
        fromId: (j['from_id'] as int?) ?? 0,
        toId: j['to_id'] as int,
        count: (j['count'] as int?) ?? 0,
        createdAt: j['created_at'] as int,
      );

  Map<String, dynamic> toJson() => {
        'id': id,
        'network': network,
        'chat_id': chatId,
        'summary': summary,
        'urgency': urgency.name,
        'from_id': fromId,
        'to_id': toId,
        'count': count,
        'created_at': createdAt,
      };
}

/// How the AI treats one chat and when it notifies.
class ChatSettings {
  const ChatSettings({required this.network, required this.chatId, required this.digestHours, required this.notify});

  final String network;
  final String chatId;
  final int digestHours;
  final NotifyLevel notify;

  Map<String, dynamic> toJson() => {'network': network, 'chat_id': chatId, 'digest_hours': digestHours, 'notify': notify.name};
}

/// Something pushed on the live stream: a message or a group summary, and whether it deserves a notification.
class LiveEvent {
  const LiveEvent.message(StoredMessage this.message, {this.notify = false}) : digest = null;
  const LiveEvent.digest(Digest this.digest, {this.notify = false}) : message = null;

  final StoredMessage? message;
  final Digest? digest;
  final bool notify;
}

/// What a message carries besides text.
enum MediaKind {
  image('📷', 'Photo'),
  video('🎥', 'Video'),
  audio('🎤', 'Voice message'),
  file('📄', 'File');

  const MediaKind(this.icon, this.label);

  final String icon;
  final String label;
}

/// An attachment's bytes and type.
typedef MediaBytes = ({String type, Uint8List bytes});

class StoredMessage {
  const StoredMessage({
    required this.id,
    required this.network,
    required this.externalId,
    required this.chatId,
    this.chatName,
    required this.senderId,
    this.senderName,
    required this.text,
    required this.sentAt,
    required this.verdict,
    required this.policy,
    required this.aiStatus,
    this.aiReason,
    required this.receivedAt,
    this.urgency,
  });

  final int id;
  final String network;
  final String externalId;
  final String chatId;
  final String? chatName;
  final String senderId;
  final String? senderName;
  final String text;
  final int sentAt;
  final String verdict;
  final Policy policy;
  final String aiStatus;
  final String? aiReason;
  final int receivedAt;

  /// How pressing the AI found it (only messages the AI checked).
  final Urgency? urgency;

  /// In a group chat summarized every few hours: shown at once, covered by the next summary.
  bool get awaitsSummary => aiStatus == 'digest';

  String get senderLabel => senderName ?? senderId;

  /// Came through a connected account (its chat is a bridged room: `!opaque:server`, or from room version 12 on
  /// `!hash` with no server part), so it can be answered from the app.
  bool get canReply => chatId.length > 1 && chatId.startsWith('!') && !chatId.contains(RegExp(r'\s'));
  bool get isHidden => verdict == 'hidden';

  static final _placeholder = RegExp(r'^\[(image|video|audio|file)\](?:\s+([\s\S]*))?$');

  /// The photo, video, voice message or file it carries: a bridged message whose text is the server's
  /// "[image] caption" placeholder. Its bytes come from [SieveApi.media].
  MediaKind? get media {
    if (!canReply || !externalId.startsWith(r'$')) return null;
    final m = _placeholder.firstMatch(text);
    return m == null ? null : MediaKind.values.byName(m.group(1)!);
  }

  /// The text to show: a photo's caption (maybe empty), otherwise the whole text.
  String get caption => media == null ? text : (_placeholder.firstMatch(text)!.group(2) ?? '').trim();

  /// One line for the chat list: "📷 beach", "📷 Photo", or the text.
  String get previewText {
    final k = media;
    if (k == null) return text;
    final c = caption;
    return '${k.icon} ${c.isEmpty ? k.label : c}';
  }

  /// Written by the owner from Sieve (a reply), not received.
  bool get isOutgoing => verdict == 'sent';
  bool get aiUnavailable => aiStatus == 'unavailable';
  DateTime get sentTime => DateTime.fromMillisecondsSinceEpoch(sentAt);

  factory StoredMessage.fromJson(Map<String, dynamic> j) => StoredMessage(
        id: j['id'] as int,
        network: j['network'] as String,
        externalId: j['external_id'] as String,
        chatId: j['chat_id'] as String,
        chatName: j['chat_name'] as String?,
        senderId: j['sender_id'] as String,
        senderName: j['sender_name'] as String?,
        text: j['text'] as String,
        sentAt: j['sent_at'] as int,
        verdict: j['verdict'] as String,
        policy: Policy.values.byName(j['policy'] as String),
        aiStatus: j['ai_status'] as String,
        aiReason: j['ai_reason'] as String?,
        receivedAt: j['received_at'] as int,
        urgency: _urgency(j['urgency']),
      );

  StoredMessage withVerdict(String v) => StoredMessage(
        id: id,
        network: network,
        externalId: externalId,
        chatId: chatId,
        chatName: chatName,
        senderId: senderId,
        senderName: senderName,
        text: text,
        sentAt: sentAt,
        verdict: v,
        policy: policy,
        aiStatus: aiStatus,
        aiReason: aiReason,
        receivedAt: receivedAt,
        urgency: urgency,
      );
}

class Sender {
  const Sender({
    required this.network,
    required this.senderId,
    this.displayName,
    required this.lastSeen,
    required this.messageCount,
    required this.blockedCount,
  });

  final String network;
  final String senderId;
  final String? displayName;
  final int lastSeen;
  final int messageCount;
  final int blockedCount;

  String get label => displayName ?? senderId;

  factory Sender.fromJson(Map<String, dynamic> j) => Sender(
        network: j['network'] as String,
        senderId: j['sender_id'] as String,
        displayName: j['display_name'] as String?,
        lastSeen: j['last_seen'] as int,
        messageCount: j['message_count'] as int,
        blockedCount: j['blocked_count'] as int,
      );
}

class Rule {
  const Rule({required this.scope, required this.network, required this.key, required this.policy, this.label});

  final Scope scope;
  final String network;
  final String key;
  final Policy policy;
  final String? label;

  factory Rule.fromJson(Map<String, dynamic> j) => Rule(
        scope: Scope.values.byName(j['scope'] as String),
        network: j['network'] as String,
        key: j['key'] as String,
        policy: Policy.values.byName(j['policy'] as String),
        label: j['label'] as String?,
      );

  Map<String, dynamic> toJson() =>
      {'scope': scope.name, 'network': network, 'key': key, 'policy': policy.name, 'label': label};
}

/// The owner's own AI prompt for one sender or chat, given to the AI after the account's prompt.
class ContactPrompt {
  const ContactPrompt({required this.scope, required this.network, required this.key, required this.instructions});

  final Scope scope;
  final String network;
  final String key;
  final String instructions;

  factory ContactPrompt.fromJson(Map<String, dynamic> j) => ContactPrompt(
        scope: Scope.values.byName(j['scope'] as String),
        network: j['network'] as String,
        key: j['key'] as String,
        instructions: j['instructions'] as String,
      );

  Map<String, dynamic> toJson() => {'scope': scope.name, 'network': network, 'key': key, 'instructions': instructions};
}

class Settings {
  const Settings({required this.defaultPolicy, required this.aiInstructions, this.aiContext = 3});

  final Policy defaultPolicy;
  final String aiInstructions;

  /// How many earlier messages of the chat the AI sees with a new one (0 = none).
  final int aiContext;

  factory Settings.fromJson(Map<String, dynamic> j) => Settings(
        defaultPolicy: Policy.values.byName(j['default_policy'] as String),
        aiInstructions: j['ai_instructions'] as String,
        aiContext: (j['ai_context'] as int?) ?? 3,
      );

  Map<String, dynamic> toJson() =>
      {'default_policy': defaultPolicy.name, 'ai_instructions': aiInstructions, 'ai_context': aiContext};
}

/// One chat in a folder: its latest message, how many messages, and how many are unread.
class Conversation {
  const Conversation({
    required this.network,
    required this.chatId,
    this.chatName,
    required this.last,
    required this.count,
    this.hidden = 0,
    required this.unread,
    this.views = 0,
    this.group,
    this.digestHours = 0,
    this.notify = NotifyLevel.all,
    this.digest,
  });

  final String network;
  final String chatId;
  final String? chatName;
  final StoredMessage last;
  final int count;

  /// Of [count], how many the AI or a rule hid.
  final int hidden;
  final int unread;

  /// How many times the owner looked at the chat this week (opened it here, or read it on the phone).
  final int views;

  /// Each view this week counts as this much recency when ranking chats, up to [viewBoostMax] views (as on the
  /// server).
  static const viewBoostMs = 3 * 3600000;
  static const viewBoostMax = 24;

  /// Chats with something visible first, then by [rank], then the newest.
  static int compare(Conversation a, Conversation b) {
    final byHidden = (a.last.isHidden ? 1 : 0).compareTo(b.last.isHidden ? 1 : 0);
    if (byHidden != 0) return byHidden;
    final byRank = b.rank.compareTo(a.rank);
    return byRank != 0 ? byRank : b.last.id.compareTo(a.last.id);
  }

  /// The latest message's time, moved later by how often the chat was looked at this week.
  int get rank => last.receivedAt + (views < viewBoostMax ? views : viewBoostMax) * viewBoostMs;

  /// What the server says (from the bridge, or guessed); null from an older server.
  final bool? group;

  /// 0: the AI checks each message; 1, 2 or 4: it summarizes the chat that often instead.
  final int digestHours;
  final NotifyLevel notify;

  /// The latest summary, if any.
  final Digest? digest;

  String get label => chatName ?? last.chatName ?? last.senderLabel;

  /// A group or channel: messages come from people other than the chat itself.
  bool get isGroup => group ?? (label != last.senderLabel && !last.isOutgoing);

  ChatSettings get settings => ChatSettings(network: network, chatId: chatId, digestHours: digestHours, notify: notify);

  /// The latest message as a one-liner: "You: …" for mine, "Name: …" in groups.
  String get preview {
    final text = last.previewText.replaceAll('\n', ' ');
    if (last.isOutgoing) return 'You: $text';
    if (label != last.senderLabel) return '${last.senderLabel}: $text';
    return text;
  }

  bool get canReply => last.canReply;

  factory Conversation.fromJson(Map<String, dynamic> j) => Conversation(
        network: j['network'] as String,
        chatId: j['chat_id'] as String,
        chatName: j['chat_name'] as String?,
        last: StoredMessage.fromJson(j['last'] as Map<String, dynamic>),
        count: j['count'] as int,
        hidden: (j['hidden'] as int?) ?? 0,
        unread: j['unread'] as int,
        views: (j['views'] as int?) ?? 0,
        group: j['group'] as bool?,
        digestHours: (j['digest_hours'] as int?) ?? 0,
        notify: NotifyLevel.values.asNameMap()[j['notify']] ?? NotifyLevel.all,
        digest: j['digest'] == null ? null : Digest.fromJson(j['digest'] as Map<String, dynamic>),
      );

  Conversation copyWith({
    StoredMessage? last,
    int? count,
    int? hidden,
    int? unread,
    int? views,
    int? digestHours,
    NotifyLevel? notify,
    Digest? digest,
  }) =>
      Conversation(
        network: network,
        chatId: chatId,
        chatName: chatName,
        last: last ?? this.last,
        count: count ?? this.count,
        hidden: hidden ?? this.hidden,
        unread: unread ?? this.unread,
        views: views ?? this.views,
        group: group,
        digestHours: digestHours ?? this.digestHours,
        notify: notify ?? this.notify,
        digest: digest ?? this.digest,
      );
}

/// A conversation (direct chat, group or channel) on a network.
class Chat {
  const Chat({required this.network, required this.chatId, this.name, required this.lastSeen, required this.messageCount});

  final String network;
  final String chatId;
  final String? name;
  final int lastSeen;
  final int messageCount;

  String get label => name ?? chatId;

  factory Chat.fromJson(Map<String, dynamic> j) => Chat(
        network: j['network'] as String,
        chatId: j['chat_id'] as String,
        name: j['name'] as String?,
        lastSeen: j['last_seen'] as int,
        messageCount: j['message_count'] as int,
      );
}

class Account {
  const Account({
    required this.id,
    this.email,
    this.name,
    required this.hasPassword,
    required this.google,
    this.admin = false,
    this.readOnly = false,
  });

  final int id;
  final String? email;
  final String? name;
  final bool hasPassword;
  final bool google;

  /// The super account: may list every account and open any of them read-only.
  final bool admin;

  /// This session is the super account looking at someone else's account; changes are refused.
  final bool readOnly;

  factory Account.fromJson(Map<String, dynamic> j) => Account(
        id: j['id'] as int,
        email: j['email'] as String?,
        name: j['name'] as String?,
        hasPassword: j['has_password'] as bool? ?? false,
        google: j['google'] as bool? ?? false,
        admin: j['admin'] as bool? ?? false,
        readOnly: j['read_only'] as bool? ?? false,
      );
}

/// A signed-in session: the bearer token and who it belongs to.
class AuthSession {
  const AuthSession({required this.token, required this.account});
  final String token;
  final Account account;

  factory AuthSession.fromJson(Map<String, dynamic> j) =>
      AuthSession(token: j['token'] as String, account: Account.fromJson(j['account'] as Map<String, dynamic>));
}

/// What the server offers for signing in.
class Providers {
  const Providers({required this.registration, required this.google});
  final bool registration;
  final bool google;

  factory Providers.fromJson(Map<String, dynamic> j) =>
      Providers(registration: j['registration'] as bool? ?? false, google: j['google'] as bool? ?? false);
}

/// A chat network that can be connected (WhatsApp, Telegram, …) and its connected accounts.
class Network {
  const Network({required this.network, required this.name, required this.available, required this.logins});

  final String network;
  final String name;
  final bool available;
  final List<String> logins;

  bool get connected => logins.isNotEmpty;

  factory Network.fromJson(Map<String, dynamic> j) => Network(
        network: j['network'] as String,
        name: j['name'] as String,
        available: j['available'] as bool? ?? true,
        logins: ((j['logins'] as List?) ?? const []).cast<String>(),
      );
}

/// One way to sign in to a network (e.g. QR code, phone number).
class LoginFlow {
  const LoginFlow({required this.id, required this.name, required this.description});
  final String id;
  final String name;
  final String description;

  factory LoginFlow.fromJson(Map<String, dynamic> j) => LoginFlow(
        id: j['id'] as String,
        name: j['name'] as String? ?? j['id'] as String,
        description: j['description'] as String? ?? '',
      );
}

/// A form field the bridge asks for (phone number, code, password, …).
class LoginField {
  const LoginField({required this.id, required this.type, required this.name, this.description = '', this.defaultValue, this.options = const []});

  final String id;
  final String type;
  final String name;
  final String description;
  final String? defaultValue;
  final List<String> options;

  bool get secret => type == 'password';

  factory LoginField.fromJson(Map<String, dynamic> j) => LoginField(
        id: j['id'] as String,
        type: j['type'] as String? ?? 'text',
        name: (j['name'] as String?) ?? j['id'] as String,
        description: j['description'] as String? ?? '',
        defaultValue: j['default_value'] as String?,
        options: ((j['options'] as List?) ?? const []).map((o) => '$o').toList(),
      );
}

/// One step of a bridge sign-in (mautrix provisioning API v3), as relayed by the server.
class LoginStep {
  const LoginStep({
    required this.processId,
    required this.type,
    required this.stepId,
    this.instructions = '',
    this.fields = const [],
    this.displayType,
    this.displayData,
    this.userLoginId,
  });

  final String processId;

  /// user_input, display_and_wait, complete (others are not supported in the app).
  final String type;
  final String stepId;
  final String instructions;
  final List<LoginField> fields;

  /// For display_and_wait: qr, code, emoji or nothing.
  final String? displayType;
  final String? displayData;
  final String? userLoginId;

  bool get supported => const {'user_input', 'display_and_wait', 'complete'}.contains(type);

  factory LoginStep.fromJson(Map<String, dynamic> j) {
    final input = j['user_input'] as Map<String, dynamic>?;
    final display = j['display_and_wait'] as Map<String, dynamic>?;
    final complete = j['complete'] as Map<String, dynamic>?;
    return LoginStep(
      processId: j['login_id'] as String,
      type: j['type'] as String,
      stepId: j['step_id'] as String,
      instructions: j['instructions'] as String? ?? '',
      fields: ((input?['fields'] as List?) ?? const []).map((f) => LoginField.fromJson(f as Map<String, dynamic>)).toList(),
      displayType: display?['type'] as String?,
      displayData: display?['data'] as String?,
      userLoginId: complete?['user_login_id'] as String?,
    );
  }
}

/// A sign-in that failed with a message for the user.
class SignInError implements Exception {
  const SignInError(this.message);
  final String message;
  @override
  String toString() => message;
}
