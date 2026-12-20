import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'models.dart';
import 'push.dart';
import 'platform.dart';
import 'sse.dart';

class ApiException implements Exception {
  ApiException(this.status, this.message);
  final int status;
  final String message;
  @override
  String toString() => 'HTTP $status: $message';
}

/// The session is missing, expired or was signed out: the user must sign in again.
class UnauthorizedException extends ApiException {
  UnauthorizedException() : super(401, 'Your session has ended. Please sign in again.');
}

/// Client for the sieve backend REST + SSE API.
class SieveApi {
  /// [token] is the session token; empty before signing in.
  SieveApi(String baseUrl, this.token, {http.Client? client})
      : base = Uri.parse(baseUrl.trim().replaceAll(RegExp(r'/+$'), '')),
        _client = client ?? defaultHttpClient();

  final Uri base;
  final String token;
  final http.Client _client;

  static const _requestTimeout = Duration(seconds: 20);

  /// A display_and_wait step blocks on the server until the QR is scanned or replaced (about a minute).
  static const _stepTimeout = Duration(seconds: 160);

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
      {Map<String, String>? query, Object? body, bool allowNotFound = false, bool signIn = false, Duration? timeout}) async {
    final req = http.Request(method, _uri(path, query));
    if (token.isNotEmpty) req.headers['authorization'] = 'Bearer $token';
    if (body != null) {
      req.headers['content-type'] = 'application/json';
      req.body = jsonEncode(body);
    }
    final t = timeout ?? _requestTimeout;
    final resp = await http.Response.fromStream(await _client.send(req).timeout(t)).timeout(t);
    _check(resp.statusCode, resp.body, allowNotFound: allowNotFound, signIn: signIn);
    return resp;
  }

  /// [signIn]: a 401 means wrong credentials (show the server's message), not an ended session.
  static void _check(int status, String body, {bool allowNotFound = false, bool signIn = false}) {
    if (status == 401 && !signIn) throw UnauthorizedException();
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

  /// Answers a message in its chat, sent through the connected account as the user. Returns the stored
  /// reply (null from a server that doesn't store replies).
  Future<StoredMessage?> reply(int id, String text) async {
    final r = await _send('POST', '/v1/messages/$id/reply', body: {'text': text});
    return r.body.isEmpty ? null : StoredMessage.fromJson(_obj(r));
  }

  /// A message's photo, video or file; with [thumb] the small picture shown in the chat (a video's frame).
  Future<MediaBytes> media(int id, {bool thumb = false}) async {
    final r = await _send('GET', '/v1/messages/$id/media',
        query: thumb ? {'thumb': '1'} : null, timeout: const Duration(seconds: 90));
    return (type: r.headers['content-type'] ?? 'application/octet-stream', bytes: r.bodyBytes);
  }

  /// Chats with messages in [view], most recently active first.
  Future<List<Conversation>> conversations({Folder view = Folder.inbox}) async =>
      _list(await _send('GET', '/v1/conversations', query: {'view': view.name})).map(Conversation.fromJson).toList();

  /// One chat's messages in [view], newest first (the inbox includes the owner's replies).
  Future<List<StoredMessage>> chatMessages(String network, String chatId,
      {Folder view = Folder.inbox, int? before, int limit = 50}) async {
    final r = await _send('GET', '/v1/messages', query: {
      'view': view.name,
      'network': network,
      'chat_id': chatId,
      if (before != null) 'before': '$before',
      'limit': '$limit',
    });
    return _list(r).map(StoredMessage.fromJson).toList();
  }

  /// A chat's summaries, newest first (older than summary [before] if given); empty from an older server.
  Future<List<Digest>> digests(String network, String chatId, {int? before, int limit = 50}) async {
    final r = await _send('GET', '/v1/digests',
        query: {'network': network, 'chat_id': chatId, if (before != null) 'before': '$before', 'limit': '$limit'}, allowNotFound: true);
    if (r.statusCode == 404) return const [];
    return _list(r).map(Digest.fromJson).toList();
  }

  /// The chat has been read up to message [lastId].
  /// The chat was opened: counts toward its rank in the list. Returns its views this week.
  Future<int> noteView(String network, String chatId) async =>
      _obj(await _send('POST', '/v1/conversations/view', body: {'network': network, 'chat_id': chatId}))['views'] as int;

  Future<void> markRead(String network, String chatId, int lastId) =>
      _send('POST', '/v1/conversations/read', body: {'network': network, 'chat_id': chatId, 'last_id': lastId});

  Future<List<Sender>> senders() async => _list(await _send('GET', '/v1/senders')).map(Sender.fromJson).toList();

  Future<List<Rule>> rules() async => _list(await _send('GET', '/v1/rules')).map(Rule.fromJson).toList();

  Future<void> putRule(Rule rule) => _send('PUT', '/v1/rules', body: rule.toJson());

  /// False if there was no such rule.
  Future<bool> deleteRule(Scope scope, String network, String key) async {
    final r = await _send('DELETE', '/v1/rules',
        body: {'scope': scope.name, 'network': network, 'key': key}, allowNotFound: true);
    return r.statusCode != 404;
  }

  Future<List<ContactPrompt>> prompts() async =>
      _list(await _send('GET', '/v1/prompts')).map(ContactPrompt.fromJson).toList();

  /// Sets one sender's or chat's AI prompt; empty instructions remove it.
  Future<void> putPrompt(ContactPrompt p) => _send('PUT', '/v1/prompts', body: p.toJson());

  Future<Settings> settings() async =>
      Settings.fromJson(jsonDecode((await _send('GET', '/v1/settings')).body) as Map<String, dynamic>);

  Future<void> putSettings(Settings s) => _send('PUT', '/v1/settings', body: s.toJson());

  static Map<String, dynamic> _obj(http.Response r) => jsonDecode(r.body) as Map<String, dynamic>;

  // ---------- accounts ----------

  Future<Providers> providers() async => Providers.fromJson(_obj(await _send('GET', '/v1/auth/providers', signIn: true)));

  Future<AuthSession> login(String email, String password) async => AuthSession.fromJson(
      _obj(await _send('POST', '/v1/auth/login', body: {'email': email, 'password': password}, signIn: true)));

  Future<AuthSession> register(String email, String password, {String? name}) async =>
      AuthSession.fromJson(_obj(await _send('POST', '/v1/auth/register',
          body: {'email': email, 'password': password, if (name != null && name.isNotEmpty) 'name': name}, signIn: true)));

  /// Trades the one-time code from the Google sign-in redirect for a session.
  /// [verifier] is the secret whose challenge started this sign-in (see `auth_challenge.dart`).
  Future<AuthSession> exchangeCode(String code, String verifier) async => AuthSession.fromJson(
      _obj(await _send('POST', '/v1/auth/exchange', body: {'code': code, 'verifier': verifier}, signIn: true)));

  /// Where to send the browser for Google sign-in; [client] is `web` or `app`, [challenge] from `challengeFor`.
  String googleStartUrl(String client, String challenge) =>
      _uri('/v1/auth/google/start', {'client': client, 'challenge': challenge}).toString();

  Future<void> logout() => _send('POST', '/v1/auth/logout');

  Future<Account> me() async => Account.fromJson(_obj(await _send('GET', '/v1/me')));

  /// Super account only: every account on the server.
  Future<List<Account>> adminAccounts() async =>
      _list(await _send('GET', '/v1/admin/accounts')).map(Account.fromJson).toList();

  /// Super account only: a read-only session in another account.
  Future<AuthSession> viewAccount(int id) async =>
      AuthSession.fromJson(_obj(await _send('POST', '/v1/admin/accounts/$id/view')));

  /// Creates a new forwarder token for POST /v1/ingest (replacing the old one); shown once.
  Future<String> rotateIngestToken() async => _obj(await _send('POST', '/v1/ingest-token'))['token'] as String;

  Future<List<Chat>> chats() async => _list(await _send('GET', '/v1/chats')).map(Chat.fromJson).toList();

  // ---------- connecting networks ----------

  Future<List<Network>> networks() async =>
      _list(await _send('GET', '/v1/networks', timeout: const Duration(seconds: 45))).map(Network.fromJson).toList();

  static String _seg(String s) => Uri.encodeComponent(s);

  Future<List<LoginFlow>> flows(String network) async {
    final r = _obj(await _send('GET', '/v1/networks/${_seg(network)}/flows'));
    return ((r['flows'] as List?) ?? const []).map((f) => LoginFlow.fromJson(f as Map<String, dynamic>)).toList();
  }

  Future<LoginStep> startLogin(String network, String flow) async =>
      LoginStep.fromJson(_obj(await _send('POST', '/v1/networks/${_seg(network)}/login/start/${_seg(flow)}', timeout: _stepTimeout)));

  /// Answers [step]: `user_input` with [values] (field id → value), or `display_and_wait` to wait for the next step.
  /// A `display_and_wait` that a proxy cut off (Cloudflare gives up after 100 s with 524, gateways with 504)
  /// throws [TimeoutException] like a client-side timeout: nothing happened yet, so the caller asks again.
  Future<LoginStep> submitStep(String network, LoginStep step, String kind, [Map<String, String>? values]) async {
    try {
      return LoginStep.fromJson(_obj(await _send(
          'POST', '/v1/networks/${_seg(network)}/login/${_seg(step.processId)}/${_seg(step.stepId)}/${_seg(kind)}',
          body: values ?? const <String, String>{}, timeout: _stepTimeout)));
    } on ApiException catch (e) {
      if (kind == 'display_and_wait' && (e.status == 504 || e.status == 524)) {
        throw TimeoutException('proxy ended the wait (HTTP ${e.status})');
      }
      rethrow;
    }
  }

  Future<void> cancelLogin(String network, String processId) =>
      _send('POST', '/v1/networks/${_seg(network)}/login/${_seg(processId)}/cancel');

  Future<void> logoutNetwork(String network, String loginId) =>
      _send('DELETE', '/v1/networks/${_seg(network)}/logins/${_seg(loginId)}');

  /// Firebase settings for push, or null when the server doesn't push.
  Future<PushConfig?> pushConfig() async {
    final r = await _send('GET', '/v1/push/config', allowNotFound: true);
    return r.statusCode == 404 ? null : PushConfig.fromJson(_obj(r));
  }

  /// This phone gets pushes for the signed-in account.
  Future<void> addPushToken(String token) => _send('POST', '/v1/push-tokens', body: {'token': token, 'platform': 'android'});

  Future<void> removePushToken(String token) => _send('DELETE', '/v1/push-tokens', body: {'token': token});

  /// Sets how the AI treats one chat and when it notifies.
  Future<void> putChatSettings(ChatSettings c) => _send('PUT', '/v1/chat-settings', body: c.toJson());

  /// Messages and group summaries as they arrive. Ends or throws when the connection drops.
  Stream<LiveEvent> live() async* {
    final req = http.Request('GET', _uri('/v1/stream'))
      ..headers['authorization'] = 'Bearer $token'
      ..headers['accept'] = 'text/event-stream';
    final resp = await _client.send(req).timeout(_requestTimeout);
    if (resp.statusCode != 200) {
      _check(resp.statusCode, await resp.stream.bytesToString());
      throw ApiException(resp.statusCode, 'unexpected status');
    }
    await for (final ev in parseSse(resp.stream.timeout(_streamIdleTimeout))) {
      if (ev.event != 'message' && ev.event != 'digest') continue;
      final j = jsonDecode(ev.data) as Map<String, dynamic>;
      final notify = j['notify'] == true;
      yield ev.event == 'message'
          ? LiveEvent.message(StoredMessage.fromJson(j), notify: notify)
          : LiveEvent.digest(Digest.fromJson(j), notify: notify);
    }
  }

  void close() => _client.close();
}
