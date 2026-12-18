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
  bool get isHidden => verdict == 'hidden';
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

class Settings {
  const Settings({required this.defaultPolicy, required this.aiInstructions});

  final Policy defaultPolicy;
  final String aiInstructions;

  factory Settings.fromJson(Map<String, dynamic> j) => Settings(
        defaultPolicy: Policy.values.byName(j['default_policy'] as String),
        aiInstructions: j['ai_instructions'] as String,
      );

  Map<String, dynamic> toJson() => {'default_policy': defaultPolicy.name, 'ai_instructions': aiInstructions};
}
