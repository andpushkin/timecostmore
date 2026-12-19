import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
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

  Finder familyUnread(String n) => find.descendant(of: find.byKey(const Key('conversation-whatsapp-!room:hs')), matching: find.text(n));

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
    expect(familyUnread('2'), findsOneWidget, reason: 'Family has two unread');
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
    expect(fake.reads['whatsapp|!room:hs'], 3, reason: 'read up to the newest message, the hidden one included');
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(familyUnread('2'), findsNothing, reason: 'no unread left');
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
    expect(c.conversations.first.preview, 'You: On my way');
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

  testWidgets('a chat in a room whose id has no server part can be answered', (tester) async {
    // Room version 12 ids are "!" and a hash, without ":server".
    final fake = FakeBackend()
      ..inbox.clear()
      ..inbox.add(messageJson(5, text: 'hi there', chatId: '!Vh3Xq0mTn7c2LwYbS1fKpRz8uE4dGa6jHiNoQ5yWv9A', chatName: 'Kate'));
    await home(tester, fake);
    await open(tester, 'Kate');
    expect(find.byKey(ChatScreen.composerKey), findsOneWidget);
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

  testWidgets('hidden messages fold into one row in their chat; a tap shows them, and a sender can be let through', (tester) async {
    final fake = FakeBackend();
    final c = await home(tester, fake);
    expect(find.text('Hidden'), findsNothing, reason: 'no separate folder: one list of chats');
    expect(find.text('Mom: second'), findsOneWidget, reason: 'the preview skips the hidden message');
    await open(tester, 'Family');
    expect(find.text('SALE'), findsNothing, reason: 'folded');
    final fold = find.textContaining('1 message hidden by AI');
    expect(fold, findsOneWidget);
    expect(find.textContaining('promo'), findsOneWidget, reason: 'the row says why');
    await tester.tap(fold);
    await tester.pumpAndSettle();
    expect(find.text('SALE'), findsOneWidget);
    expect(find.text('Hidden by AI: promo'), findsOneWidget);
    expect(tester.getTopLeft(find.text('second')).dy, lessThan(tester.getTopLeft(find.text('SALE')).dy), reason: 'in its place in time');
    expect(find.byKey(ChatScreen.composerKey), findsOneWidget, reason: 'the chat can be answered');
    await tester.tap(find.text('Always show this sender'));
    await tester.pumpAndSettle();
    expect(fake.rules.single, containsPair('policy', 'allow'));
    expect(fake.hidden, isEmpty);
    expect(find.text('SALE'), findsOneWidget, reason: 'still there, now as a normal message');
    expect(find.textContaining('hidden by AI'), findsNothing);
    expect((c.conversations.single.last.id, c.conversations.single.hidden), (3, 0));
  });

  testWidgets('hidden messages can be folded again', (tester) async {
    await home(tester, FakeBackend());
    await open(tester, 'Family');
    await tester.tap(find.textContaining('hidden by AI'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Hide again'));
    await tester.pumpAndSettle();
    expect(find.text('SALE'), findsNothing);
  });

  testWidgets('a chat with only hidden messages is listed after the others, marked as hidden', (tester) async {
    final fake = twoChats()
      ..hidden.add(messageJson(7, text: 'WIN A PRIZE', verdict: 'hidden', reason: 'spam', chatId: '!ads:hs', chatName: 'Ads', senderName: 'Ads'));
    await home(tester, fake);
    expect(find.text('Ads'), findsOneWidget);
    expect(tester.getTopLeft(find.text('Family')).dy, lessThan(tester.getTopLeft(find.text('Ads')).dy));
    final preview = tester.widget<Text>(find.text('WIN A PRIZE'));
    expect(preview.style?.fontStyle, FontStyle.italic);
  });

  test('live messages move their chat to the top as unread, or join the open chat', () async {
    final fake = twoChats();
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    expect(c.conversations.first.chatId, '!work:hs');
    fake.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(9, text: 'pushed'))}\n\n';
    await c.runLiveOnce();
    expect(c.conversations.first.chatId, '!room:hs');
    expect((c.conversations.first.preview, c.conversations.first.unread), ('Mom: pushed', 3));

    await c.openChat(c.conversations.first);
    fake.sseBody = 'event: message\ndata: ${jsonEncode(messageJson(10, text: 'again'))}\n\n';
    await c.runLiveOnce();
    expect(c.thread!.messages.first.text, 'again');
    expect(c.conversations.first.unread, 0, reason: 'the open chat is being read');
    expect(fake.reads['whatsapp|!room:hs'], 10);
  });
}
