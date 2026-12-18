import 'package:flutter_secure_storage/flutter_secure_storage.dart';

class ServerConfig {
  const ServerConfig({required this.url, required this.token});
  final String url;
  final String token;
}

/// Where the server URL and API token are kept between launches.
abstract class ConfigStore {
  Future<ServerConfig?> load();
  Future<void> save(ServerConfig c);
  Future<void> clear();
}

/// Keychain (iOS) / Keystore-backed storage (Android).
class SecureConfigStore implements ConfigStore {
  SecureConfigStore([FlutterSecureStorage? storage]) : _s = storage ?? const FlutterSecureStorage();

  final FlutterSecureStorage _s;
  static const _url = 'server_url';
  static const _token = 'api_token';

  @override
  Future<ServerConfig?> load() async {
    final url = await _s.read(key: _url);
    final token = await _s.read(key: _token);
    if (url == null || token == null) return null;
    return ServerConfig(url: url, token: token);
  }

  @override
  Future<void> save(ServerConfig c) async {
    await _s.write(key: _url, value: c.url);
    await _s.write(key: _token, value: c.token);
  }

  @override
  Future<void> clear() async {
    await _s.delete(key: _url);
    await _s.delete(key: _token);
  }
}
