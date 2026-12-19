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
    final chat = c.conversations.single;
    expect((chat.last.id, chat.count, chat.hidden), (2, 3, 1), reason: 'one list; the preview is the latest message not hidden');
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

  test('a chat opens with all its messages, hidden ones too', () async {
    await c.refresh();
    await c.openChat(c.conversations.single);
    expect(c.thread!.messages.map((m) => (m.id, m.isHidden)), [(3, true), (2, false), (1, false)]);
    expect(backend.requests.where((r) => r.url.path == '/v1/messages').last.url.queryParameters['view'], 'all');
  });

  test('alwaysShow on a hidden message adds an allow rule and shows it where it is', () async {
    await c.refresh();
    await c.openChat(c.conversations.single);
    await c.alwaysShow(c.thread!.messages.firstWhere((m) => m.isHidden));
    expect(backend.rules.single, containsPair('policy', 'allow'));
    expect(backend.rules.single, containsPair('key', '@whatsapp_1:hs'));
    expect(backend.requests.any((r) => r.method == 'POST' && r.url.path == '/v1/messages/3/show'), isTrue);
    expect(backend.hidden, isEmpty, reason: 'un-hidden on the server, not just locally');
    expect(c.thread!.messages.map((m) => (m.id, m.isHidden)), [(3, false), (2, false), (1, false)]);
    expect((c.conversations.single.last.id, c.conversations.single.hidden), (3, 0));
  });

  test('a live session updates the chat a pushed message belongs to', () async {
    await c.refresh();
    backend.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(9, text: 'pushed'))}\n\n';
    await c.runLiveOnce();
    expect(c.conversations.single.last.text, 'pushed');
    expect(c.conversations.single.count, 4);
  });

  test('a hidden message arriving live counts in its chat but does not replace the preview', () async {
    await c.refresh();
    backend.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(9, text: 'ad', verdict: 'hidden', reason: 'promo'))}\n\n';
    await c.runLiveOnce();
    final chat = c.conversations.single;
    expect((chat.last.id, chat.count, chat.hidden, chat.unread), (2, 4, 2, 2));
  });

  test('saveSettings persists and updates state', () async {
    await c.saveSettings(const Settings(defaultPolicy: Policy.block, aiInstructions: 'x'));
    expect(backend.settings, {'default_policy': 'block', 'ai_instructions': 'x', 'ai_context': 3});
    expect(c.settings?.defaultPolicy, Policy.block);
  });
}
