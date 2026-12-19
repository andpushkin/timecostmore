import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/platform.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';
import 'package:sieve_inbox/src/ui/chat_screen.dart';

import 'fixtures.dart';

Widget wrap(Widget w) => MaterialApp(home: Scaffold(body: w));

void main() {
  testWidgets('a bubble in a group shows sender, text and AI reason', (tester) async {
    final hidden = StoredMessage.fromJson(messageJson(3, text: 'BIG SALE', verdict: 'hidden', reason: 'promo'));
    var tapped = false;
    await tester.pumpWidget(wrap(MessageBubble(message: hidden, showSender: true, onAlwaysShow: () => tapped = true)));
    expect(find.text('Mom'), findsOneWidget);
    expect(find.text('BIG SALE'), findsOneWidget);
    expect(find.textContaining('promo'), findsOneWidget);
    await tester.tap(find.byKey(MessageBubble.alwaysShowKey));
    expect(tapped, isTrue);
  });

  testWidgets('a bubble flags messages the AI could not check', (tester) async {
    final j = messageJson(4)..['ai_status'] = 'unavailable';
    await tester.pumpWidget(wrap(MessageBubble(message: StoredMessage.fromJson(j), showSender: false)));
    expect(find.textContaining('not checked'), findsOneWidget);
    expect(find.text('Mom'), findsNothing, reason: 'a direct chat needs no sender name');
    expect(find.byKey(MessageBubble.alwaysShowKey), findsNothing);
  });

  testWidgets('my own message sits on the right', (tester) async {
    final mine = StoredMessage.fromJson(messageJson(5, text: 'On my way', verdict: 'sent', senderId: 'owner', senderName: 'Owner'));
    await tester.pumpWidget(wrap(MessageBubble(message: mine, showSender: true)));
    expect(mine.isOutgoing, isTrue);
    expect(find.text('Owner'), findsNothing);
    final box = tester.getRect(find.text('On my way'));
    expect(box.center.dx, greaterThan(400), reason: 'right side of an 800 px screen');
  });

  testWidgets('home: tabs show inbox, hidden, contacts; contact policy can be changed', (tester) async {
    final backend = FakeBackend();
    final c = InboxController(SieveApi('https://h', 't', client: backend.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));

    expect(find.text('Family'), findsOneWidget);
    expect(find.text('Mom: second'), findsOneWidget);

    await tester.tap(find.text('Hidden'));
    await tester.pumpAndSettle();
    expect(find.text('Mom: SALE'), findsOneWidget);

    await tester.tap(find.text('Contacts'));
    await tester.pumpAndSettle();
    expect(find.text('Mom'), findsOneWidget);
    await tester.tap(find.text('Block'));
    await tester.pumpAndSettle();
    expect(backend.rules.single['policy'], 'block');
    expect(c.policyFor(c.senders.single), Policy.block);

    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(find.byKey(HomeScreen.instructionsKey), findsOneWidget);
  });

  test('the phone apps use the backend built into them', () {
    expect(serverUrl(), 'https://timecostmorebackend.andpushkin.com');
  });

  testWidgets('settings do not show the server address', (tester) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: FakeBackend().client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.text('Sign out'), 200, scrollable: find.byType(Scrollable).last);
    expect(find.text('Sign out'), findsOneWidget);
    expect(find.textContaining('h.example'), findsNothing);
  });

  testWidgets('home shows a demo badge in demo mode', (tester) async {
    final c = InboxController(SieveApi('https://h', 't', client: FakeBackend().client));
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {}, demo: true)));
    expect(find.text('DEMO'), findsOneWidget);
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    expect(find.text('DEMO'), findsNothing);
  });
}
