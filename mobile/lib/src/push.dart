/// Push notifications on the phone (Android: Firebase Cloud Messaging, through the app's native code).
library;

/// The Firebase settings the server gives the app (GET /v1/push/config).
class PushConfig {
  const PushConfig({required this.apiKey, required this.appId, required this.senderId, required this.projectId});

  final String apiKey;
  final String appId;
  final String senderId;
  final String projectId;

  factory PushConfig.fromJson(Map<String, dynamic> j) => PushConfig(
        apiKey: j['api_key'] as String,
        appId: j['app_id'] as String,
        senderId: j['sender_id'] as String,
        projectId: j['project_id'] as String,
      );

  Map<String, String> toChannelArgs() => {'apiKey': apiKey, 'appId': appId, 'senderId': senderId, 'projectId': projectId};
}

/// This phone's side of push: permission and its device token.
abstract class PushService {
  /// This platform gets pushes (Android).
  bool get supported;

  /// Asks to show notifications (Android 13+ asks the person once); true when allowed.
  Future<bool> askPermission();

  /// Starts Firebase with [config] and returns this phone's push token.
  Future<String> token(PushConfig config);

  /// Drops the token, so nothing more arrives here (signing out).
  Future<void> deleteToken();
}

class NoPush implements PushService {
  const NoPush();

  @override
  bool get supported => false;

  @override
  Future<bool> askPermission() async => false;

  @override
  Future<String> token(PushConfig config) => throw UnsupportedError('no push on this platform');

  @override
  Future<void> deleteToken() async {}
}

/// Where push stands, for Settings.
enum PushStatus {
  /// Not set up yet, or this platform has none.
  none('Push notifications are not available here'),
  starting('Setting up push notifications…'),
  on('On: urgent messages and summaries arrive even when Sieve is closed. Each chat sets what notifies (chat → ⚙).'),
  serverOff('Off: this server has no push set up'),
  blocked('Off: notifications for Sieve are not allowed. Allow them in Android settings, then try again.'),
  failed('Off: push could not be set up');

  const PushStatus(this.label);
  final String label;
}
