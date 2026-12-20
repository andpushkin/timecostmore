import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// Small choices kept on this device between launches (e.g. the chat list filters); not secrets.
abstract class Prefs {
  Future<String?> read(String key);
  Future<void> write(String key, String value);
}

/// The same storage as the session (Keychain / Keystore on phones, the browser's local storage on the web), under
/// keys of its own.
class SecurePrefs implements Prefs {
  SecurePrefs([FlutterSecureStorage? storage]) : _s = storage ?? const FlutterSecureStorage();

  final FlutterSecureStorage _s;

  @override
  Future<String?> read(String key) => _s.read(key: 'pref_$key');

  @override
  Future<void> write(String key, String value) => _s.write(key: 'pref_$key', value: value);
}

/// Kept only while the app runs (the demo, tests).
class MemoryPrefs implements Prefs {
  final values = <String, String>{};

  @override
  Future<String?> read(String key) async => values[key];

  @override
  Future<void> write(String key, String value) async => values[key] = value;
}
