import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/models.dart';

import 'fixtures.dart';

void main() {
  late FakeBackend backend;
  late SieveApi api;

  setUp(() {
    backend = FakeBackend();
    api = SieveApi('https://sieve.example.com/', 'tok', client: backend.client);
  });

  test('messages sends bearer token and query, parses fields, ignores unknown ones', () async {
    final list = await api.messages(view: Folder.hidden, before: 10, limit: 20);
    final req = backend.requests.single;
    expect(req.url.toString(), 'https://sieve.example.com/v1/messages?view=hidden&before=10&limit=20');
    expect(req.headers['authorization'], 'Bearer tok');
    expect(list.single.text, 'SALE');
    expect(list.single.aiReason, 'promo');
    expect(list.single.policy, Policy.ai);
    expect(list.single.senderLabel, 'Mom');
    expect(list.single.isHidden, isTrue);
  });

  test('401 becomes UnauthorizedException, other errors ApiException', () async {
    backend.status = 401;
    await expectLater(api.senders(), throwsA(isA<UnauthorizedException>()));
    backend.status = 500;
    await expectLater(api.senders(), throwsA(isA<ApiException>().having((e) => e.status, 'status', 500)));
  });

  test('putRule and deleteRule', () async {
    await api.putRule(const Rule(scope: Scope.sender, network: 'whatsapp', key: '@x:hs', policy: Policy.block));
    final put = backend.requests.last;
    expect(put.method, 'PUT');
    expect(jsonDecode(put.body), {'scope': 'sender', 'network': 'whatsapp', 'key': '@x:hs', 'policy': 'block', 'label': null});
    expect((await api.rules()).single.policy, Policy.block);
    expect(await api.deleteRule(Scope.sender, 'whatsapp', '@x:hs'), isTrue);
    expect(await api.deleteRule(Scope.sender, 'whatsapp', '@x:hs'), isFalse, reason: '404 means already gone');
  });

  test('settings roundtrip', () async {
    await api.putSettings(const Settings(defaultPolicy: Policy.allow, aiInstructions: 'only urgent'));
    final s = await api.settings();
    expect(s.defaultPolicy, Policy.allow);
    expect(s.aiInstructions, 'only urgent');
  });

  test('live() yields message events, skips keep-alives and other events', () async {
    backend.sseBody = ': keep-alive\n\n'
        'event: message\ndata: ${jsonEncode(messageJson(7, text: 'live!'))}\n\n'
        'event: other\ndata: {}\n\n'
        'event: message\ndata: ${jsonEncode(messageJson(8))}\n\n';
    final got = [for (final e in await api.live().toList()) e.message!];
    expect(got.map((m) => m.id), [7, 8]);
    expect(got.first.text, 'live!');
    expect(backend.requests.single.headers['accept'], 'text/event-stream');
  });

  group('validateBaseUrl', () {
    test('accepts https and local http', () {
      expect(SieveApi.validateBaseUrl('https://sieve.example.com'), isNull);
      expect(SieveApi.validateBaseUrl('http://10.0.2.2:8787'), isNull, reason: 'Android emulator host');
      expect(SieveApi.validateBaseUrl('http://localhost:8787'), isNull);
    });
    test('rejects plain http to remote hosts and garbage', () {
      expect(SieveApi.validateBaseUrl('http://sieve.example.com'), isNotNull);
      expect(SieveApi.validateBaseUrl('sieve.example.com'), isNotNull);
      expect(SieveApi.validateBaseUrl(''), isNotNull);
    });
  });
}
