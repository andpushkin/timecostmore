import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/demo.dart';
import 'package:sieve_inbox/src/models.dart';

void main() {
  late DemoBackend demo;
  late SieveApi api;

  setUp(() {
    demo = DemoBackend(liveInterval: const Duration(milliseconds: 20), seed: 1);
    api = SieveApi(DemoBackend.url, 'demo', client: demo.client);
  });

  test('starts with a realistic inbox, hidden folder and contacts', () async {
    final inbox = await api.messages();
    final hidden = await api.messages(view: Folder.hidden);
    expect(inbox.length, greaterThanOrEqualTo(5));
    expect(inbox.map((m) => m.network).toSet(), containsAll(['whatsapp', 'telegram']));
    expect(hidden, isNotEmpty);
    expect(hidden.every((m) => (m.aiReason ?? '').isNotEmpty), isTrue, reason: 'hidden ones explain why');
    expect(inbox.first.id, greaterThan(inbox.last.id), reason: 'newest first');
    expect(await api.senders(), isNotEmpty);
    expect((await api.settings()).defaultPolicy, Policy.ai);
  });

  test('paging with before/limit', () async {
    final first = await api.messages(limit: 2);
    final next = await api.messages(before: first.last.id, limit: 2);
    expect(first, hasLength(2));
    expect(next.first.id, lessThan(first.last.id));
  });

  test('rules and settings persist for the session', () async {
    final s = (await api.senders()).first;
    await api.putRule(Rule(scope: Scope.sender, network: s.network, key: s.senderId, policy: Policy.block));
    expect((await api.rules()).single.policy, Policy.block);
    expect(await api.deleteRule(Scope.sender, s.network, s.senderId), isTrue);
    await api.putSettings(const Settings(defaultPolicy: Policy.allow, aiInstructions: 'x'));
    expect((await api.settings()).aiInstructions, 'x');
  });

  test('show moves a hidden message to the inbox', () async {
    final h = (await api.messages(view: Folder.hidden)).first;
    final shown = await api.showMessage(h.id);
    expect(shown?.isHidden, isFalse);
    expect((await api.messages()).any((m) => m.id == h.id), isTrue);
    expect((await api.messages(view: Folder.hidden)).any((m) => m.id == h.id), isFalse);
  });

  test('live stream keeps delivering new shown messages', () async {
    final before = (await api.messages()).first.id;
    final got = [for (final e in await api.live().take(2).toList().timeout(const Duration(seconds: 5))) e.message!];
    expect(got.every((m) => m.id > before), isTrue);
    expect(got.every((m) => !m.isHidden), isTrue);
  });

  test('blocked senders never appear in the live stream', () async {
    for (final s in await api.senders()) {
      await api.putRule(Rule(scope: Scope.sender, network: s.network, key: s.senderId, policy: Policy.block));
    }
    final got = await api.live().take(1).toList().timeout(const Duration(milliseconds: 400), onTimeout: () => []);
    expect(got, isEmpty);
  });
}
