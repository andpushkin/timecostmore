import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';

import 'digest_test.dart' show FakeNotifier;
import 'fixtures.dart';

const hour = 3600000;

/// Mom's chat (message 1, 20 h old) and a channel (message 2, 1 h old) nobody opens.
FakeBackend twoChats({int momViews = 0}) {
  const now = 1700000000000 + 48 * hour;
  final fake = FakeBackend()
    ..inbox.clear()
    ..hidden.clear()
    ..inbox.addAll([
      messageJson(2, text: 'breaking', chatId: '!news:hs', chatName: 'News', senderName: 'News')..['received_at'] = now - hour,
      messageJson(1, text: 'dinner?', chatId: '!mom:hs', chatName: 'Mom')..['received_at'] = now - 20 * hour,
    ]);
  if (momViews > 0) fake.views['whatsapp|!mom:hs'] = momViews;
  return fake;
}

void main() {
  test('chats come ranked by how often they were opened this week and how recent they are', () async {
    final c = InboxController(SieveApi('https://h', 't', client: twoChats(momViews: 7).client), notifier: FakeNotifier());
    await c.refresh();
    expect(c.conversations.map((x) => (x.label, x.views)), [('Mom', 7), ('News', 0)],
        reason: '7 views count as 21 h: above a newer message in a chat never opened');
  });

  test('opening a chat counts as a view and moves it up', () async {
    final fake = twoChats();
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    expect(c.conversations.map((x) => x.label), ['News', 'Mom']);
    fake.views['whatsapp|!mom:hs'] = 6; // seen on other days
    await c.openChat(c.conversations.last);
    expect(fake.requests.where((r) => r.method == 'POST' && r.url.path == '/v1/conversations/view'), hasLength(1));
    expect(c.conversations.map((x) => (x.label, x.views)), [('Mom', 7), ('News', 0)]);
  });

  test('a new message in a chat you never open does not jump above one you open often', () async {
    final fake = twoChats(momViews: 7);
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    final news = messageJson(3, text: 'more', chatId: '!news:hs', chatName: 'News', senderName: 'News')
      ..['received_at'] = 1700000000000 + 48 * hour;
    fake.sseBody = 'event: message\ndata: ${jsonEncode({...news, 'notify': false})}\n\n';
    await c.runLiveOnce();
    expect(c.conversations.map((x) => (x.label, x.preview)), [('Mom', 'dinner?'), ('News', 'more')]);
  });

  test('the super account looking on does not count as a view', () async {
    final fake = twoChats()..readOnly = true;
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    await c.openChat(c.conversations.last);
    expect(fake.requests.where((r) => r.url.path == '/v1/conversations/view'), isEmpty);
  });
}
