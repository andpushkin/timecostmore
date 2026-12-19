import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';

import 'fixtures.dart';

void main() {
  late FakeBackend backend;
  late InboxController c;

  setUp(() {
    backend = FakeBackend();
    c = InboxController(SieveApi('https://h', 't', client: backend.client));
  });

  test('mergeNewest inserts by id descending and ignores duplicates', () {
    final a = StoredMessage.fromJson(messageJson(1));
    final b = StoredMessage.fromJson(messageJson(2));
    final c3 = StoredMessage.fromJson(messageJson(3));
    var list = mergeNewest([a], c3);
    list = mergeNewest(list, b);
    list = mergeNewest(list, c3);
    expect(list.map((m) => m.id), [3, 2, 1]);
  });

  test('refresh loads every tab', () async {
    await c.refresh();
    expect(c.inbox.map((m) => m.id), [2, 1]);
    expect(c.hidden.single.aiReason, 'promo');
    expect(c.senders.single.displayName, 'Mom');
    expect(c.settings?.defaultPolicy, Policy.ai);
    expect(c.error, isNull);
  });

  test('refresh surfaces auth errors as a message', () async {
    backend.status = 401;
    await c.refresh();
    expect(c.error, contains('sign in'));
    expect(c.unauthorized, isTrue);
  });

  test('sender policy: set, read back, and reset to default', () async {
    await c.refresh();
    final mom = c.senders.single;
    expect(c.policyFor(mom), isNull, reason: 'no rule yet = default');
    await c.setSenderPolicy(mom, Policy.block);
    expect(c.policyFor(mom), Policy.block);
    expect(backend.rules.single['policy'], 'block');
    await c.setSenderPolicy(mom, null);
    expect(c.policyFor(mom), isNull);
    expect(backend.rules, isEmpty);
  });

  test('alwaysShow on a hidden message adds an allow rule and moves it to the inbox', () async {
    await c.refresh();
    await c.alwaysShow(c.hidden.single);
    expect(backend.rules.single, containsPair('policy', 'allow'));
    expect(backend.rules.single, containsPair('key', '@whatsapp_1:hs'));
    expect(backend.requests.any((r) => r.method == 'POST' && r.url.path == '/v1/messages/3/show'), isTrue);
    expect(backend.hidden, isEmpty, reason: 'un-hidden on the server, not just locally');
    expect(c.hidden, isEmpty);
    expect(c.inbox.first.id, 3);
    expect(c.inbox.first.isHidden, isFalse);
  });

  test('a live session merges pushed messages into the inbox', () async {
    await c.refresh();
    backend.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(9, text: 'pushed'))}\n\n';
    await c.runLiveOnce();
    expect(c.inbox.first.text, 'pushed');
    expect(c.inbox.map((m) => m.id), [9, 2, 1]);
  });

  test('saveSettings persists and updates state', () async {
    await c.saveSettings(const Settings(defaultPolicy: Policy.block, aiInstructions: 'x'));
    expect(backend.settings, {'default_policy': 'block', 'ai_instructions': 'x', 'ai_context': 3});
    expect(c.settings?.defaultPolicy, Policy.block);
  });
}
