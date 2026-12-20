import 'dart:convert';

import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:sieve_inbox/src/demo.dart' show conversationsOf;

Map<String, dynamic> messageJson(int id,
        {String text = 'hello',
        String verdict = 'shown',
        String? reason,
        String chatId = '!room:hs',
        String chatName = 'Family',
        String senderId = '@whatsapp_1:hs',
        String senderName = 'Mom'}) =>
    {
      'id': id,
      'network': 'whatsapp',
      'external_id': 'e$id',
      'chat_id': chatId,
      'chat_name': chatName,
      'sender_id': senderId,
      'sender_name': senderName,
      'text': text,
      'sent_at': 1700000000000,
      'verdict': verdict,
      'policy': 'ai',
      'ai_status': 'ok',
      'ai_reason': reason,
      'received_at': 1700000000500 + id,
      'some_future_field': true,
    };

/// A tiny in-memory stand-in for the sieve backend.
class FakeBackend {
  final requests = <http.Request>[];
  final inbox = <Map<String, dynamic>>[messageJson(2, text: 'second'), messageJson(1, text: 'first')];
  final hidden = <Map<String, dynamic>>[messageJson(3, text: 'SALE', verdict: 'hidden', reason: 'promo')];
  final rules = <Map<String, dynamic>>[];
  final prompts = <Map<String, dynamic>>[];

  /// Replies sent: {'id': message id, 'text': ...}.
  final replies = <Map<String, dynamic>>[];
  int replyStatus = 200;

  /// Read up to, per "network|chat_id" (POST /v1/conversations/read).
  final reads = <String, int>{};

  /// Views this week, per "network|chat_id" (POST /v1/conversations/view adds one).
  final views = <String, int>{};

  /// Per "network|chat_id": settings saved (PUT /v1/chat-settings) and the latest summary.
  final chatSettings = <String, Map<String, dynamic>>{};

  /// Firebase settings the server hands out (null: no push on this server), and phones registered.
  Map<String, dynamic>? pushConfig;
  final pushTokens = <String>[];
  final digests = <String, Map<String, dynamic>>{};

  /// Summaries before each chat's latest, newest first (GET /v1/digests).
  final olderDigests = <Map<String, dynamic>>[];

  /// A server from before contact prompts: /v1/prompts is 404.
  bool noPrompts = false;
  Map<String, dynamic> settings = {'default_policy': 'ai', 'ai_instructions': ''};
  String sseBody = '';
  int status = 200;
  bool google = true;
  final chats = <Map<String, dynamic>>[
    {'network': 'whatsapp', 'chat_id': '!room:hs', 'name': 'Family', 'last_seen': 5, 'message_count': 3},
    {'network': 'telegram', 'chat_id': '!news:hs', 'name': null, 'last_seen': 4, 'message_count': 0},
  ];
  final networks = <Map<String, dynamic>>[
    {'network': 'whatsapp', 'name': 'WhatsApp', 'available': true, 'logins': <String>[]},
    {'network': 'telegram', 'name': 'Telegram', 'available': true, 'logins': ['777']},
  ];
  bool loggedOut = false;

  /// /v1/me says this session is the super account, or a read-only view of another account.
  bool admin = false;
  bool readOnly = false;

  /// The verifier the app presented when exchanging a Google sign-in code.
  String? exchangeVerifier;

  /// Bridge sign-ins the app cancelled (process ids).
  final cancelled = <String>[];

  /// Statuses a proxy answers the next WhatsApp QR waits with, before the real answer (e.g. Cloudflare's 524).
  List<int> waitGatewayTimeouts = [];

  /// Attachments by message id (GET /v1/messages/{id}/media): full size, and the small picture (?thumb=1).
  final media = <int, List<int>>{};
  final thumbs = <int, List<int>>{};

  MockClient get client => MockClient.streaming((req, bodyStream) async {
        final body = await bodyStream.bytesToString();
        final copy = http.Request(req.method, req.url)
          ..headers.addAll(req.headers)
          ..body = body;
        requests.add(copy);
        if (status != 200) return _json(status, {'error': 'nope'});
        final path = req.url.path;
        final mediaPath = RegExp(r'^/v1/messages/(\d+)/media$').firstMatch(path);
        if (req.method == 'GET' && mediaPath != null) {
          final id = int.parse(mediaPath.group(1)!);
          final bytes = req.url.queryParameters['thumb'] == '1' ? thumbs[id] ?? media[id] : media[id];
          if (bytes == null) return _json(404, {'error': 'This message has no attachment that can be shown'});
          return http.StreamedResponse(Stream.value(bytes), 200, headers: {'content-type': 'image/png'});
        }
        switch ('${req.method} $path') {
          case 'GET /v1/auth/providers':
            return _json(200, {'password': true, 'registration': true, 'google': google});
          case 'POST /v1/auth/login':
            final b = jsonDecode(body) as Map<String, dynamic>;
            if (b['password'] != 'password-123') return _json(401, {'error': 'Wrong email or password'});
            return _json(200, {'token': 'sess-1', 'account': _account(b['email'] as String)});
          case 'POST /v1/auth/register':
            final b = jsonDecode(body) as Map<String, dynamic>;
            if (b['email'] == 'taken@x.io') return _json(409, {'error': 'An account with this email already exists'});
            return _json(201, {'token': 'sess-new', 'account': _account(b['email'] as String)});
          case 'POST /v1/auth/exchange':
            final b = jsonDecode(body) as Map<String, dynamic>;
            if (b['verifier'] == null) return _json(400, {'error': 'verifier is required'});
            exchangeVerifier = b['verifier'] as String;
            if (b['code'] != 'good') return _json(401, {'error': 'Sign-in link expired; try again'});
            return _json(200, {'token': 'sess-g', 'account': _account('g@gmail.com')});
          case 'POST /v1/auth/logout':
            loggedOut = true;
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'GET /v1/me':
            return _json(200, {..._account('ann@x.io'), 'admin': admin, 'read_only': readOnly});
          case 'GET /v1/admin/accounts':
            return _json(200, [
              {..._account('ann@x.io'), 'admin': true},
              {'id': 2, 'email': 'u@x.io', 'name': 'U', 'has_password': false, 'google': true, 'admin': false},
            ]);
          case 'POST /v1/admin/accounts/2/view':
            return _json(200, {
              'token': 'view-2',
              'account': {'id': 2, 'email': 'u@x.io', 'name': 'U', 'has_password': false, 'google': true, 'read_only': true},
            });
          case 'POST /v1/ingest-token':
            return _json(200, {'token': 'fwd-123'});
          case 'GET /v1/chats':
            return _json(200, chats);
          case 'GET /v1/networks':
            return _json(200, networks);
          case 'GET /v1/networks/whatsapp/flows':
            return _json(200, {
              'flows': [
                {'id': 'qr', 'name': 'QR code', 'description': 'Scan with WhatsApp on your phone'},
                {'id': 'phone', 'name': 'Pairing code', 'description': 'Enter a code on your phone'},
              ]
            });
          case 'POST /v1/networks/whatsapp/login/start/qr':
            return _json(200, {
              'login_id': 'p1',
              'type': 'display_and_wait',
              'step_id': 'fi.mau.whatsapp.login.qr',
              'instructions': 'Scan the QR code',
              'display_and_wait': {'type': 'qr', 'data': 'QR-1'},
            });
          case 'POST /v1/networks/whatsapp/login/p1/fi.mau.whatsapp.login.qr/display_and_wait':
            if (waitGatewayTimeouts.isNotEmpty) {
              return http.StreamedResponse(Stream.value(utf8.encode('<html>A timeout occurred</html>')),
                  waitGatewayTimeouts.removeAt(0), headers: {'content-type': 'text/html'});
            }
            return _json(200, {
              'login_id': 'p1',
              'type': 'complete',
              'step_id': 'fi.mau.whatsapp.login.complete',
              'complete': {'user_login_id': '4915'},
            });
          case 'POST /v1/networks/whatsapp/login/p1/cancel':
          case 'POST /v1/networks/telegram/login/t1/cancel':
            cancelled.add(path.split('/')[5]);
            return _json(200, {});
          case 'GET /v1/networks/telegram/flows':
            return _json(200, {
              'flows': [
                {'id': 'phone', 'name': 'Phone number', 'description': ''}
              ]
            });
          case 'POST /v1/networks/telegram/login/start/phone':
            return _json(200, {
              'login_id': 't1',
              'type': 'user_input',
              'step_id': 'fi.mau.telegram.login.code',
              'instructions': 'Enter the code Telegram sent you',
              'user_input': {
                'fields': [
                  {'id': 'fi.mau.telegram.login.code', 'type': '2fa_code', 'name': 'Code'}
                ]
              },
            });
          case 'POST /v1/networks/telegram/login/t1/fi.mau.telegram.login.code/user_input':
            final b = jsonDecode(body) as Map<String, dynamic>;
            if (b['fi.mau.telegram.login.code'] != '12345') return _json(400, {'error': 'Invalid code'});
            return _json(200, {
              'login_id': 't1',
              'type': 'complete',
              'step_id': 'fi.mau.telegram.login.complete',
              'complete': {'user_login_id': '888'},
            });
          case 'DELETE /v1/networks/telegram/logins/777':
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'GET /v1/messages':
            // Like the server: newest first, ids below `before`, at most `limit`.
            final q = req.url.queryParameters;
            final before = int.tryParse(q['before'] ?? '');
            final limit = int.tryParse(q['limit'] ?? '') ?? 50;
            final all = switch (q['view']) {
              'hidden' => hidden,
              'all' => [...inbox, ...hidden]..sort((a, b) => (b['id'] as int).compareTo(a['id'] as int)),
              _ => inbox,
            };
            final chat = q['chat_id'];
            if (q['view'] == 'all' && chat == null) return _json(400, {'error': 'view=all lists one chat'});
            return _json(
                200,
                all
                    .where((m) => before == null || (m['id'] as int) < before)
                    .where((m) => chat == null || (m['chat_id'] == chat && m['network'] == q['network']))
                    .take(limit)
                    .toList());
          case 'GET /v1/conversations':
            final view = req.url.queryParameters['view'];
            return _json(
                200,
                conversationsOf(switch (view) { 'hidden' => hidden, 'all' => [...inbox, ...hidden], _ => inbox }, view == 'hidden' ? null : reads,
                    settings: chatSettings, digests: digests, views: views));
          case 'GET /v1/digests':
            final q = req.url.queryParameters;
            final d = digests['${q['network']}|${q['chat_id']}'];
            return _json(200, [?d, ...olderDigests.where((x) => x['network'] == q['network'] && x['chat_id'] == q['chat_id'])]);
          case 'GET /v1/push/config':
            return pushConfig == null ? _json(404, {'error': 'Push notifications are not set up on this server'}) : _json(200, pushConfig!);
          case 'POST /v1/push-tokens':
            if (readOnly) return _json(403, {'error': 'Read-only'});
            pushTokens.add((jsonDecode(body) as Map<String, dynamic>)['token'] as String);
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'DELETE /v1/push-tokens':
            pushTokens.remove((jsonDecode(body) as Map<String, dynamic>)['token']);
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'PUT /v1/chat-settings':
            final b = jsonDecode(body) as Map<String, dynamic>;
            if (readOnly) return _json(403, {'error': 'Read-only'});
            chatSettings['${b['network']}|${b['chat_id']}'] = b;
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'POST /v1/conversations/view':
            if (readOnly) return _json(403, {'error': 'Read-only'});
            final b = jsonDecode(body) as Map<String, dynamic>;
            final k = '${b['network']}|${b['chat_id']}';
            views[k] = (views[k] ?? 0) + 1;
            return _json(200, {'views': views[k]});
          case 'POST /v1/conversations/read':
            final b = jsonDecode(body) as Map<String, dynamic>;
            final k = '${b['network']}|${b['chat_id']}';
            reads[k] = [reads[k] ?? 0, b['last_id'] as int].reduce((a, b) => a > b ? a : b);
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'GET /v1/senders':
            return _json(200, [
              {'network': 'whatsapp', 'sender_id': '@whatsapp_1:hs', 'display_name': 'Mom', 'last_seen': 1, 'message_count': 3, 'blocked_count': 0}
            ]);
          case 'GET /v1/prompts':
            if (noPrompts) return http.StreamedResponse(const Stream.empty(), 404);
            return _json(200, prompts);
          case 'PUT /v1/prompts':
            final p = jsonDecode(body) as Map<String, dynamic>;
            prompts.removeWhere((x) => x['scope'] == p['scope'] && x['network'] == p['network'] && x['key'] == p['key']);
            if ((p['instructions'] as String).trim().isNotEmpty) prompts.add(p);
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'GET /v1/rules':
            return _json(200, rules);
          case 'PUT /v1/rules':
            final r = jsonDecode(body) as Map<String, dynamic>;
            rules.removeWhere((x) => x['scope'] == r['scope'] && x['network'] == r['network'] && x['key'] == r['key']);
            rules.add(r);
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'DELETE /v1/rules':
            final k = jsonDecode(body) as Map<String, dynamic>;
            final before = rules.length;
            rules.removeWhere((x) => x['scope'] == k['scope'] && x['network'] == k['network'] && x['key'] == k['key']);
            return http.StreamedResponse(const Stream.empty(), rules.length < before ? 204 : 404);
          case 'GET /v1/settings':
            return _json(200, settings);
          case 'PUT /v1/settings':
            settings = jsonDecode(body) as Map<String, dynamic>;
            return http.StreamedResponse(const Stream.empty(), 204);
          case 'GET /v1/stream':
            return http.StreamedResponse(Stream.value(utf8.encode(sseBody)), 200,
                headers: {'content-type': 'text/event-stream'});
        }
        final reply = RegExp(r'^/v1/messages/(\d+)/reply$').firstMatch(path);
        if (req.method == 'POST' && reply != null) {
          if (replyStatus != 200) return _json(replyStatus, {'error': 'The reply could not be sent; try again'});
          final id = int.parse(reply.group(1)!);
          final text = (jsonDecode(body) as Map<String, dynamic>)['text'] as String;
          replies.add({'id': id, 'text': text});
          final to = [...inbox, ...hidden].firstWhere((m) => m['id'] == id);
          final newest = [...inbox, ...hidden].map((m) => m['id'] as int).fold(0, (a, b) => a > b ? a : b);
          final sent = messageJson(newest + 1,
              text: text, verdict: 'sent', chatId: to['chat_id'] as String, senderId: 'owner', senderName: 'Owner')
            ..['ai_status'] = 'none';
          inbox.insert(0, sent);
          return _json(200, sent);
        }
        final show = RegExp(r'^/v1/messages/(\d+)/show$').firstMatch(path);
        if (req.method == 'POST' && show != null) {
          final id = int.parse(show.group(1)!);
          final i = hidden.indexWhere((m) => m['id'] == id);
          if (i < 0) return http.StreamedResponse(const Stream.empty(), 404);
          final m = hidden.removeAt(i)..['verdict'] = 'shown';
          inbox.insert(0, m);
          return _json(200, m);
        }
        return http.StreamedResponse(const Stream.empty(), 404);
      });

  static Map<String, dynamic> _account(String email) =>
      {'id': 1, 'email': email, 'name': 'Ann', 'has_password': true, 'google': false};

  static http.StreamedResponse _json(int status, Object body) =>
      http.StreamedResponse(Stream.value(utf8.encode(jsonEncode(body))), status,
          headers: {'content-type': 'application/json'});
}
