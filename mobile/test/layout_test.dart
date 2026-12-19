import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/ui/chat_screen.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

/// Family (ids 1, 2 from Mom; 3 hidden) plus a newer Work chat (id 4 from Alex).
FakeBackend twoChats() => FakeBackend()
  ..inbox.insert(
    0,
    messageJson(
      4,
      text: 'deploy?',
      chatId: '!work:hs',
      chatName: 'Work',
      senderId: '@whatsapp_2:hs',
      senderName: 'Alex',
    ),
  );

void main() {
  Future<InboxController> home(WidgetTester tester, Size size, [FakeBackend? fake]) async {
    tester.view.physicalSize = size;
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final c = InboxController(SieveApi('https://h.example', 't', client: (fake ?? twoChats()).client));
    await c.refresh();
    await tester.pumpWidget(
      MaterialApp(
        home: HomeScreen(controller: c, onSignOut: () {}),
      ),
    );
    await tester.pumpAndSettle();
    return c;
  }

  const desktop = Size(1400, 900);
  const phone = Size(400, 800);

  testWidgets('on a computer the chat list and the open chat sit side by side, like WhatsApp Web', (tester) async {
    await home(tester, desktop);
    expect(find.byType(NavigationRail), findsOneWidget, reason: 'sections on the left edge');
    expect(find.byType(NavigationBar), findsNothing);
    expect(find.byKey(HomeScreen.welcomeKey), findsOneWidget, reason: 'no chat open yet');

    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.byType(ChatScreen), findsOneWidget);
    expect(find.text('first'), findsOneWidget);
    expect(find.text('Work'), findsOneWidget, reason: 'the list stays next to the chat');
    expect(find.byType(BackButton), findsNothing, reason: 'nothing to go back to');
    expect(tester.getTopLeft(find.text('Work')).dx, lessThan(tester.getTopLeft(find.text('first')).dx));

    await tester.tap(find.text('Work'));
    await tester.pumpAndSettle();
    expect(find.text('deploy?'), findsWidgets);
    expect(find.text('first'), findsNothing, reason: 'the other chat replaced it');
  });

  testWidgets('on a phone a chat opens full screen and back returns to the list', (tester) async {
    await home(tester, phone);
    expect(find.byType(NavigationBar), findsOneWidget);
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.text('first'), findsOneWidget);
    expect(find.text('Work'), findsNothing);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text('Work'), findsOneWidget);
  });

  testWidgets('search narrows the chat list', (tester) async {
    await home(tester, phone);
    await tester.enterText(find.byKey(HomeScreen.searchKey), 'wor');
    await tester.pumpAndSettle();
    expect(find.text('Work'), findsOneWidget);
    expect(find.text('Family'), findsNothing);
  });

  testWidgets('the Unread filter keeps only chats with something unread', (tester) async {
    final fake = twoChats();
    await home(tester, phone, fake);
    await tester.tap(find.text('Work'));
    await tester.pumpAndSettle();
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(HomeScreen.unreadFilterKey));
    await tester.pumpAndSettle();
    expect(find.text('Family'), findsOneWidget);
    expect(find.text('Work'), findsNothing, reason: 'read already');
  });

  testWidgets("in a group, a person's messages in a row show their name once", (tester) async {
    await home(tester, phone);
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.text('first'), findsOneWidget);
    expect(find.text('second'), findsOneWidget);
    expect(find.text('Mom'), findsOneWidget);
  });

  testWidgets('the chat header names the network the way it spells itself', (tester) async {
    await home(tester, phone);
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.text('WhatsApp'), findsOneWidget);
  });

  testWidgets('a long AI reason never hides the Show button of a folded row', (tester) async {
    final fake = twoChats();
    fake.hidden
      ..clear()
      ..add(
        messageJson(
          3,
          text: 'SALE',
          verdict: 'hidden',
          reason: 'group chatter about something nobody asked for, no action needed at all',
        ),
      );
    await home(tester, phone, fake);
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.text('Show'), findsOneWidget);
    await tester.tap(find.text('Show'));
    await tester.pumpAndSettle();
    expect(find.text('SALE'), findsOneWidget);
  });

  testWidgets('every chat in the list says where it comes from', (tester) async {
    final fake = twoChats()
      ..inbox.insert(0, {
        ...messageJson(
          6,
          text: 'news',
          chatId: '!tg:hs',
          chatName: 'Kate',
          senderId: '@telegram_1:hs',
          senderName: 'Kate',
        ),
        'network': 'telegram',
      });
    await home(tester, phone, fake);
    Finder inTile(String key, String text) => find.descendant(of: find.byKey(Key(key)), matching: find.text(text));
    expect(inTile('conversation-whatsapp-!room:hs', 'WhatsApp'), findsOneWidget);
    expect(inTile('conversation-telegram-!tg:hs', 'Telegram'), findsOneWidget);
  });

  testWidgets('every contact says where it comes from', (tester) async {
    await home(tester, phone);
    await tester.tap(find.text('Contacts'));
    await tester.pumpAndSettle();
    final card = find.byKey(const Key('sender-whatsapp-@whatsapp_1:hs'));
    expect(card, findsOneWidget);
    expect(find.descendant(of: card, matching: find.text('WhatsApp')), findsOneWidget);
  });
}
