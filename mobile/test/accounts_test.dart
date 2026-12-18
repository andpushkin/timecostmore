import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/auth_challenge.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/demo.dart';
import 'package:sieve_inbox/src/models.dart';

import 'fixtures.dart';

void main() {
  group('sign-in API', () {
    test('login returns a session and sends no bearer token', () async {
      final fake = FakeBackend();
      final api = SieveApi('https://s.example', '', client: fake.client);
      final s = await api.login('ann@x.io', 'password-123');
      expect(s.token, 'sess-1');
      expect(s.account.email, 'ann@x.io');
      expect(fake.requests.single.headers.containsKey('authorization'), isFalse);
      expect(jsonDecode(fake.requests.single.body), {'email': 'ann@x.io', 'password': 'password-123'});
    });

    test('wrong password is a readable error, not "session expired"', () async {
      final api = SieveApi('https://s.example', '', client: FakeBackend().client);
      await expectLater(
          api.login('ann@x.io', 'nope'),
          throwsA(isA<ApiException>()
              .having((e) => e.message, 'message', 'Wrong email or password')
              .having((e) => e is UnauthorizedException, 'not session expiry', isFalse)));
    });

    test('register, exchange, providers, google URL', () async {
      final fake = FakeBackend();
      final api = SieveApi('https://s.example/', '', client: fake.client);
      expect((await api.register('new@x.io', 'password-123', name: 'New')).token, 'sess-new');
      await expectLater(api.register('taken@x.io', 'password-123'),
          throwsA(isA<ApiException>().having((e) => e.status, 'status', 409)));
      expect((await api.exchangeCode('good', 'my-verifier')).token, 'sess-g');
      final p = await api.providers();
      expect((p.google, p.registration), (true, true));
      expect(api.googleStartUrl('web', 'CH'), 'https://s.example/v1/auth/google/start?client=web&challenge=CH');
    });
  });

  group('networks API', () {
    test('lists networks and chats; runs a login step by step', () async {
      final fake = FakeBackend();
      final api = SieveApi('https://s.example', 'sess', client: fake.client);
      final nets = await api.networks();
      expect(nets.map((n) => (n.network, n.connected)), [('whatsapp', false), ('telegram', true)]);
      final chats = await api.chats();
      expect(chats.map((c) => c.label), ['Family', '!news:hs']);

      final flows = await api.flows('whatsapp');
      expect(flows.map((f) => f.id), ['qr', 'phone']);
      final step = await api.startLogin('whatsapp', 'qr');
      expect((step.processId, step.type, step.displayType, step.displayData), ('p1', 'display_and_wait', 'qr', 'QR-1'));
      final done = await api.submitStep('whatsapp', step, 'display_and_wait');
      expect((done.type, done.userLoginId), ('complete', '4915'));
      await api.cancelLogin('whatsapp', 'p1');
      await api.logoutNetwork('telegram', '777');
      expect(fake.requests.every((r) => r.headers['authorization'] == 'Bearer sess'), isTrue);
    });

    test('a proxy cutting a long wait (Cloudflare 524, gateway 504) means "keep waiting"', () async {
      final fake = FakeBackend()..waitGatewayTimeouts = [524, 504];
      final api = SieveApi('https://s.example', 'sess', client: fake.client);
      final step = await api.startLogin('whatsapp', 'qr');
      for (var i = 0; i < 2; i++) {
        await expectLater(api.submitStep('whatsapp', step, 'display_and_wait'), throwsA(isA<TimeoutException>()));
      }
      expect((await api.submitStep('whatsapp', step, 'display_and_wait')).type, 'complete');
    });

    test('user_input steps parse fields and send values', () {
      final step = LoginStep.fromJson({
        'login_id': 'p2',
        'type': 'user_input',
        'step_id': 'fi.mau.telegram.login.phone_number',
        'instructions': 'Your phone number',
        'user_input': {
          'fields': [
            {'id': 'fi.mau.telegram.login.phone_number', 'type': 'phone_number', 'name': 'Phone number', 'description': 'With country code'},
          ]
        },
      });
      expect(step.fields.single.type, 'phone_number');
      expect(step.fields.single.name, 'Phone number');
      expect(step.supported, isTrue);
      expect(LoginStep.fromJson({'login_id': 'p', 'type': 'cookies', 'step_id': 's'}).supported, isFalse);
    });
  });

  group('controller', () {
    test('loads chats, networks and account; chat policies; sign out', () async {
      final fake = FakeBackend();
      final c = InboxController(SieveApi('https://s.example', 'sess', client: fake.client));
      await c.refresh();
      expect(c.chats.length, 2);
      expect(c.networks.length, 2);
      expect(c.account?.email, 'ann@x.io');
      expect(c.anyConnected, isTrue);

      final family = c.chats.first;
      expect(c.policyForChat(family), isNull);
      await c.setChatPolicy(family, Policy.block);
      expect(fake.rules.single, containsPair('scope', 'chat'));
      expect(fake.rules.single, containsPair('key', '!room:hs'));
      expect(c.policyForChat(family), Policy.block);
      await c.setChatPolicy(family, null);
      expect(fake.rules, isEmpty);

      expect(await c.newForwarderToken(), 'fwd-123');
      await c.signOut();
      expect(fake.loggedOut, isTrue);
      c.dispose();
    });
  });

  group('demo', () {
    test('WhatsApp QR login completes and the network shows as connected', () async {
      final demo = DemoBackend(liveInterval: const Duration(hours: 1), stepDelay: Duration.zero, seed: 1);
      final api = SieveApi(DemoBackend.url, 'demo', client: demo.client);
      expect((await api.networks()).firstWhere((n) => n.network == 'whatsapp').connected, isFalse);
      final flows = await api.flows('whatsapp');
      var step = await api.startLogin('whatsapp', flows.first.id);
      expect(step.displayType, 'qr');
      while (step.type != 'complete') {
        step = await api.submitStep('whatsapp', step, 'display_and_wait');
      }
      expect((await api.networks()).firstWhere((n) => n.network == 'whatsapp').connected, isTrue);
      expect((await api.chats()).any((c) => c.network == 'whatsapp'), isTrue);
      demo.dispose();
    });

    test('Telegram phone login asks for number, then code', () async {
      final demo = DemoBackend(liveInterval: const Duration(hours: 1), stepDelay: Duration.zero, seed: 1);
      final api = SieveApi(DemoBackend.url, 'demo', client: demo.client);
      var step = await api.startLogin('telegram', 'phone');
      expect(step.fields.single.type, 'phone_number');
      step = await api.submitStep('telegram', step, 'user_input', {step.fields.single.id: '+44 7700 900123'});
      expect(step.fields.single.type, '2fa_code');
      step = await api.submitStep('telegram', step, 'user_input', {step.fields.single.id: '12345'});
      expect(step.type, 'complete');
      expect((await api.networks()).firstWhere((n) => n.network == 'telegram').logins, isNotEmpty);
      await api.logoutNetwork('telegram', (await api.networks()).firstWhere((n) => n.network == 'telegram').logins.first);
      expect((await api.networks()).firstWhere((n) => n.network == 'telegram').connected, isFalse);
      demo.dispose();
    });
  });

  test('Google sign-in challenge is base64url(SHA-256(verifier)), as the server checks', () {
    expect(challengeFor('abc'), 'ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0');
    final v = newVerifier();
    expect(v.length, greaterThanOrEqualTo(43));
    expect(RegExp(r'^[A-Za-z0-9_-]+$').hasMatch(v), isTrue);
    expect(newVerifier(), isNot(v));
  });
}
