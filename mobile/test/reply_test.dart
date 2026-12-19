import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  Future<void> inbox(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
  }

  testWidgets('a message is answered in its chat', (tester) async {
    final fake = FakeBackend();
    await inbox(tester, fake);
    await tester.tap(find.text('Reply').first);
    await tester.pumpAndSettle();
    expect(find.text('Reply to Mom'), findsOneWidget);
    await tester.enterText(find.byKey(HomeScreen.replyKey), '  On my way ');
    await tester.tap(find.text('Send'));
    await tester.pumpAndSettle();
    expect(fake.replies, [
      {'id': 2, 'text': 'On my way'}
    ]);
    expect(find.text('Reply to Mom'), findsNothing);
    expect(find.text('Sent'), findsOneWidget);
  });

  testWidgets('a failed reply keeps the dialog and the text', (tester) async {
    final fake = FakeBackend()..replyStatus = 502;
    await inbox(tester, fake);
    await tester.tap(find.text('Reply').first);
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(HomeScreen.replyKey), 'On my way');
    await tester.tap(find.text('Send'));
    await tester.pumpAndSettle();
    expect(find.text('Reply to Mom'), findsOneWidget);
    expect(find.textContaining('could not be sent'), findsWidgets);
    expect(find.text('On my way'), findsOneWidget);
  });

  testWidgets('only messages from a connected account can be answered', (tester) async {
    final fake = FakeBackend()
      ..inbox.clear()
      ..inbox.add(messageJson(5, text: 'forwarded', chatId: 'family-group'));
    await inbox(tester, fake);
    expect(find.text('forwarded'), findsOneWidget);
    expect(find.text('Reply'), findsNothing);
  });

  testWidgets('a read-only view cannot reply', (tester) async {
    final fake = FakeBackend()..readOnly = true;
    await inbox(tester, fake);
    expect(find.text('second'), findsOneWidget);
    expect(find.text('Reply'), findsNothing);
  });
}
