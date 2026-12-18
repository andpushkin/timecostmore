import 'dart:convert';

import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

Map<String, dynamic> messageJson(int id, {String text = 'hello', String verdict = 'shown', String? reason}) => {
      'id': id,
      'network': 'whatsapp',
      'external_id': 'e$id',
      'chat_id': '!room:hs',
      'chat_name': 'Family',
      'sender_id': '@whatsapp_1:hs',
      'sender_name': 'Mom',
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
  Map<String, dynamic> settings = {'default_policy': 'ai', 'ai_instructions': ''};
  String sseBody = '';
  int status = 200;

  MockClient get client => MockClient.streaming((req, bodyStream) async {
        final body = await bodyStream.bytesToString();
        final copy = http.Request(req.method, req.url)
          ..headers.addAll(req.headers)
          ..body = body;
        requests.add(copy);
        if (status != 200) return _json(status, {'error': 'nope'});
        final path = req.url.path;
        switch ('${req.method} $path') {
          case 'GET /v1/messages':
            return _json(200, req.url.queryParameters['view'] == 'hidden' ? hidden : inbox);
          case 'GET /v1/senders':
            return _json(200, [
              {'network': 'whatsapp', 'sender_id': '@whatsapp_1:hs', 'display_name': 'Mom', 'last_seen': 1, 'message_count': 3, 'blocked_count': 0}
            ]);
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

  static http.StreamedResponse _json(int status, Object body) =>
      http.StreamedResponse(Stream.value(utf8.encode(jsonEncode(body))), status,
          headers: {'content-type': 'application/json'});
}
