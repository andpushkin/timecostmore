/// Wire types of the sieve backend API (snake_case JSON).
library;

enum Policy { allow, ai, block }

enum Scope { sender, chat }

enum Folder { inbox, hidden }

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

  String get senderLabel => senderName ?? senderId;

  /// Came through a connected account (its chat is a bridged room), so it can be answered from the app.
  bool get canReply => chatId.startsWith('!') && chatId.contains(':');
  bool get isHidden => verdict == 'hidden';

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
    required this.unread,
  });

  final String network;
  final String chatId;
  final String? chatName;
  final StoredMessage last;
  final int count;
  final int unread;

  String get label => chatName ?? last.chatName ?? last.senderLabel;

  /// A group or channel: messages come from people other than the chat itself.
  bool get isGroup => label != last.senderLabel && !last.isOutgoing;

  /// The latest message as a one-liner: "You: …" for mine, "Name: …" in groups.
  String get preview {
    final text = last.text.replaceAll('\n', ' ');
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
        unread: j['unread'] as int,
      );

  Conversation copyWith({StoredMessage? last, int? count, int? unread}) => Conversation(
        network: network,
        chatId: chatId,
        chatName: chatName,
        last: last ?? this.last,
        count: count ?? this.count,
        unread: unread ?? this.unread,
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
