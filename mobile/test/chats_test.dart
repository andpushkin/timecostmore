import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/chat_screen.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

/// Family (ids 1, 2 from Mom) plus a newer Work chat (id 4 from Alex).
FakeBackend twoChats() => FakeBackend()
  ..inbox.insert(0, messageJson(4, text: 'deploy?', chatId: '!work:hs', chatName: 'Work', senderId: '@whatsapp_2:hs', senderName: 'Alex'));

void main() {
  Future<InboxController> home(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    return c;
  }

  Future<void> open(WidgetTester tester, String chat) async {
    await tester.tap(find.text(chat));
    await tester.pumpAndSettle();
  }

  testWidgets('the inbox lists chats, newest first, with the latest message and unread count', (tester) async {
    await home(tester, twoChats());
    expect(find.text('Work'), findsOneWidget);
    expect(find.text('Family'), findsOneWidget);
    expect(tester.getTopLeft(find.text('Work')).dy, lessThan(tester.getTopLeft(find.text('Family')).dy));
    expect(find.text('Alex: deploy?'), findsOneWidget, reason: 'in a group, the preview names the sender');
    expect(find.text('Mom: second'), findsOneWidget);
    expect(find.text('first'), findsNothing, reason: 'only the latest message is previewed');
    expect(find.text('2'), findsOneWidget, reason: 'Family has two unread');
  });

  testWidgets('a chat opens as a conversation, oldest at the top, and is then read', (tester) async {
    final fake = twoChats();
    await home(tester, fake);
    await open(tester, 'Family');
    expect(find.byType(ChatScreen), findsOneWidget);
    expect(find.text('first'), findsOneWidget);
    expect(find.text('second'), findsOneWidget);
    expect(find.text('deploy?'), findsNothing, reason: "another chat's message");
    expect(tester.getTopLeft(find.text('first')).dy, lessThan(tester.getTopLeft(find.text('second')).dy));
    expect(fake.reads['whatsapp|!room:hs'], 2);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text('2'), findsNothing, reason: 'no unread left');
  });

  testWidgets('a reply typed in the chat is sent and shows as mine', (tester) async {
    final fake = twoChats();
    final c = await home(tester, fake);
    await open(tester, 'Family');
    await tester.enterText(find.byKey(ChatScreen.composerKey), '  On my way ');
    await tester.tap(find.byKey(ChatScreen.sendKey));
    await tester.pumpAndSettle();
    expect(fake.replies, [
      {'id': 2, 'text': 'On my way'}
    ]);
    expect(find.text('On my way'), findsOneWidget);
    expect(tester.widget<TextField>(find.byKey(ChatScreen.composerKey)).controller!.text, isEmpty);
    expect(c.inboxChats.first.preview, 'You: On my way');
  });

  testWidgets('a failed reply keeps the text and says why', (tester) async {
    final fake = twoChats()..replyStatus = 502;
    await home(tester, fake);
    await open(tester, 'Family');
    await tester.enterText(find.byKey(ChatScreen.composerKey), 'On my way');
    await tester.tap(find.byKey(ChatScreen.sendKey));
    await tester.pumpAndSettle();
    expect(find.textContaining('could not be sent'), findsOneWidget);
    expect(tester.widget<TextField>(find.byKey(ChatScreen.composerKey)).controller!.text, 'On my way');
  });

  testWidgets('a chat that did not come through a connected account cannot be answered', (tester) async {
    final fake = FakeBackend()
      ..inbox.clear()
      ..inbox.add(messageJson(5, text: 'forwarded', chatId: 'family-group', chatName: 'Forwarded'));
    await home(tester, fake);
    await open(tester, 'Forwarded');
    expect(find.text('forwarded'), findsOneWidget);
    expect(find.byKey(ChatScreen.composerKey), findsNothing);
  });

  testWidgets('a read-only view can read chats but not answer or mark them read', (tester) async {
    final fake = FakeBackend()..readOnly = true;
    await home(tester, fake);
    await open(tester, 'Family');
    expect(find.text('second'), findsOneWidget);
    expect(find.byKey(ChatScreen.composerKey), findsNothing);
    expect(fake.reads, isEmpty);
  });

  testWidgets('hidden chats explain why, and a sender can be let through', (tester) async {
    final fake = FakeBackend();
    final c = await home(tester, fake);
    await tester.tap(find.text('Hidden'));
    await tester.pumpAndSettle();
    expect(find.text('Mom: SALE'), findsOneWidget);
    await open(tester, 'Family');
    expect(find.text('SALE'), findsOneWidget);
    expect(find.textContaining('promo'), findsOneWidget);
    expect(find.byKey(ChatScreen.composerKey), findsNothing, reason: 'answer from the inbox');
    await tester.tap(find.text('Always show this sender'));
    await tester.pumpAndSettle();
    expect(fake.rules.single, containsPair('policy', 'allow'));
    expect(fake.hidden, isEmpty);
    expect(find.text('SALE'), findsNothing, reason: 'it left the hidden folder');
    expect(c.hiddenChats, isEmpty);
    expect(c.inboxChats.single.last.id, 3);
  });

  test('live messages move their chat to the top as unread, or join the open chat', () async {
    final fake = twoChats();
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    expect(c.inboxChats.first.chatId, '!work:hs');
    fake.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(9, text: 'pushed'))}\n\n';
    await c.runLiveOnce();
    expect(c.inboxChats.first.chatId, '!room:hs');
    expect((c.inboxChats.first.preview, c.inboxChats.first.unread), ('Mom: pushed', 3));

    await c.openChat(c.inboxChats.first, Folder.inbox);
    fake.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(10, text: 'again'))}\n\n';
    await c.runLiveOnce();
    expect(c.thread!.messages.first.text, 'again');
    expect(c.inboxChats.first.unread, 0, reason: 'the open chat is being read');
    expect(fake.reads['whatsapp|!room:hs'], 10);
  });
}
