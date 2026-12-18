import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'models.dart';
import 'platform.dart';
import 'sse.dart';

class ApiException implements Exception {
  ApiException(this.status, this.message);
  final int status;
  final String message;
  @override
  String toString() => 'HTTP $status: $message';
}

class UnauthorizedException extends ApiException {
  UnauthorizedException() : super(401, 'invalid API token');
}

/// Client for the sieve backend REST + SSE API.
class SieveApi {
  SieveApi(String baseUrl, this.token, {http.Client? client})
      : base = Uri.parse(baseUrl.trim().replaceAll(RegExp(r'/+$'), '')),
        _client = client ?? defaultHttpClient();

  final Uri base;
  final String token;
  final http.Client _client;

  static const _requestTimeout = Duration(seconds: 20);

  /// The server sends a keep-alive every 15 s; silence longer than this means a dead connection.
  static const _streamIdleTimeout = Duration(seconds: 45);

  static const _plainHttpHosts = {'localhost', '127.0.0.1', '10.0.2.2'};

  /// Returns an error message, or null if the URL is acceptable.
  static String? validateBaseUrl(String url) {
    final u = Uri.tryParse(url.trim());
    if (u == null || !u.hasScheme || u.host.isEmpty) {
      return 'Enter a full URL, e.g. https://sieve.example.com';
    }
    if (u.scheme == 'https') return null;
    if (u.scheme == 'http' && _plainHttpHosts.contains(u.host)) return null;
    return 'Use https:// so your token is not sent unencrypted';
  }

  Uri _uri(String path, [Map<String, String>? query]) =>
      base.replace(path: '${base.path}$path', queryParameters: query?.isEmpty ?? true ? null : query);

  Future<http.Response> _send(String method, String path,
      {Map<String, String>? query, Object? body, bool allowNotFound = false}) async {
    final req = http.Request(method, _uri(path, query))..headers['authorization'] = 'Bearer $token';
    if (body != null) {
      req.headers['content-type'] = 'application/json';
      req.body = jsonEncode(body);
    }
    final resp = await http.Response.fromStream(await _client.send(req).timeout(_requestTimeout));
    _check(resp.statusCode, resp.body, allowNotFound: allowNotFound);
    return resp;
  }

  static void _check(int status, String body, {bool allowNotFound = false}) {
    if (status == 401) throw UnauthorizedException();
    if (status >= 400 && !(allowNotFound && status == 404)) {
      String message = body;
      try {
        message = (jsonDecode(body) as Map<String, dynamic>)['error'] as String? ?? body;
      } catch (_) {}
      throw ApiException(status, message);
    }
  }

  static List<Map<String, dynamic>> _list(http.Response r) =>
      (jsonDecode(r.body) as List).cast<Map<String, dynamic>>();

  Future<List<StoredMessage>> messages({Folder view = Folder.inbox, int? before, int limit = 50}) async {
    final r = await _send('GET', '/v1/messages', query: {
      'view': view.name,
      if (before != null) 'before': '$before',
      'limit': '$limit',
    });
    return _list(r).map(StoredMessage.fromJson).toList();
  }

  /// Moves a hidden message to the inbox on the server.
  Future<StoredMessage?> showMessage(int id) async {
    final r = await _send('POST', '/v1/messages/$id/show', allowNotFound: true);
    if (r.statusCode == 404) return null;
    return StoredMessage.fromJson(jsonDecode(r.body) as Map<String, dynamic>);
  }

  Future<List<Sender>> senders() async => _list(await _send('GET', '/v1/senders')).map(Sender.fromJson).toList();

  Future<List<Rule>> rules() async => _list(await _send('GET', '/v1/rules')).map(Rule.fromJson).toList();

  Future<void> putRule(Rule rule) => _send('PUT', '/v1/rules', body: rule.toJson());

  /// False if there was no such rule.
  Future<bool> deleteRule(Scope scope, String network, String key) async {
    final r = await _send('DELETE', '/v1/rules',
        body: {'scope': scope.name, 'network': network, 'key': key}, allowNotFound: true);
    return r.statusCode != 404;
  }

  Future<Settings> settings() async =>
      Settings.fromJson(jsonDecode((await _send('GET', '/v1/settings')).body) as Map<String, dynamic>);

  Future<void> putSettings(Settings s) => _send('PUT', '/v1/settings', body: s.toJson());

  /// Newly shown messages as they arrive. Ends or throws when the connection drops.
  Stream<StoredMessage> live() async* {
    final req = http.Request('GET', _uri('/v1/stream'))
      ..headers['authorization'] = 'Bearer $token'
      ..headers['accept'] = 'text/event-stream';
    final resp = await _client.send(req).timeout(_requestTimeout);
    if (resp.statusCode != 200) {
      _check(resp.statusCode, await resp.stream.bytesToString());
      throw ApiException(resp.statusCode, 'unexpected status');
    }
    await for (final ev in parseSse(resp.stream.timeout(_streamIdleTimeout))) {
      if (ev.event == 'message') {
        yield StoredMessage.fromJson(jsonDecode(ev.data) as Map<String, dynamic>);
      }
    }
  }

  void close() => _client.close();
}
