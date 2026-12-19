import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  Future<InboxController> contacts(WidgetTester tester, FakeBackend fake, {bool chats = false}) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Contacts'));
    await tester.pumpAndSettle();
    if (chats) {
      await tester.tap(find.text('Chats'));
      await tester.pumpAndSettle();
    }
    return c;
  }

  Finder inCard(String key, Finder f) => find.descendant(of: find.byKey(Key(key)), matching: f);
  const mom = 'sender-whatsapp-@whatsapp_1:hs';

  testWidgets('a person gets their own AI prompt', (tester) async {
    final fake = FakeBackend();
    await contacts(tester, fake);
    await tester.tap(inCard(mom, find.text('Add AI prompt')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(HomeScreen.promptKey), 'Always show what she asks me');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(fake.prompts.single,
        {'scope': 'sender', 'network': 'whatsapp', 'key': '@whatsapp_1:hs', 'instructions': 'Always show what she asks me'});
    expect(inCard(mom, find.text('Always show what she asks me')), findsOneWidget);
  });

  testWidgets('a chat gets its own AI prompt, and removing it clears it', (tester) async {
    final fake = FakeBackend()
      ..prompts.add({'scope': 'chat', 'network': 'whatsapp', 'key': '!room:hs', 'instructions': 'Only plans for me'});
    await contacts(tester, fake, chats: true);
    expect(inCard('chat-!room:hs', find.text('Only plans for me')), findsOneWidget);
    await tester.tap(inCard('chat-!room:hs', find.text('Only plans for me')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    expect(fake.prompts, isEmpty);
    expect(inCard('chat-!room:hs', find.text('Add AI prompt')), findsOneWidget);
  });

  testWidgets('a read-only view shows prompts but cannot edit them', (tester) async {
    final fake = FakeBackend()
      ..readOnly = true
      ..prompts.add({'scope': 'sender', 'network': 'whatsapp', 'key': '@whatsapp_1:hs', 'instructions': 'Be strict'});
    await contacts(tester, fake);
    expect(inCard(mom, find.text('Be strict')), findsOneWidget);
    await tester.tap(inCard(mom, find.text('Be strict')));
    await tester.pumpAndSettle();
    expect(find.byKey(HomeScreen.promptKey), findsNothing, reason: 'no editor opens');
    expect(find.text('Add AI prompt'), findsNothing);
  });

  test('a server without contact prompts still loads everything else', () async {
    final c = InboxController(SieveApi('https://h.example', 't', client: (FakeBackend()..noPrompts = true).client));
    await c.refresh();
    expect(c.error, isNull);
    expect(c.conversations, isNotEmpty);
    expect(c.prompts, isEmpty);
  });
}
