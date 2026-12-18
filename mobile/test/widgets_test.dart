import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/platform.dart';
import 'package:sieve_inbox/src/config_store.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';
import 'package:sieve_inbox/src/ui/message_tile.dart';
import 'package:sieve_inbox/src/ui/setup_screen.dart';

import 'fixtures.dart';

Widget wrap(Widget w) => MaterialApp(home: Scaffold(body: w));

void main() {
  testWidgets('setup validates URL and token, then saves trimmed values', (tester) async {
    ServerConfig? saved;
    await tester.pumpWidget(MaterialApp(home: SetupScreen(onSave: (c) => saved = c)));

    await tester.enterText(find.byKey(SetupScreen.urlKey), 'http://sieve.example.com');
    await tester.tap(find.byKey(SetupScreen.saveKey));
    await tester.pump();
    expect(find.textContaining('https://'), findsOneWidget);
    expect(find.text('Token is required'), findsOneWidget);
    expect(saved, isNull);

    await tester.enterText(find.byKey(SetupScreen.urlKey), ' https://sieve.example.com ');
    await tester.enterText(find.byKey(SetupScreen.tokenKey), ' secret ');
    await tester.tap(find.byKey(SetupScreen.saveKey));
    await tester.pump();
    expect(saved?.url, 'https://sieve.example.com');
    expect(saved?.token, 'secret');
  });

  testWidgets('message tile shows sender, chat, text and AI reason', (tester) async {
    final hidden = StoredMessage.fromJson(messageJson(3, text: 'BIG SALE', verdict: 'hidden', reason: 'promo'));
    var tapped = false;
    await tester.pumpWidget(wrap(MessageTile(message: hidden, onAlwaysShow: () => tapped = true)));
    expect(find.text('Mom'), findsOneWidget);
    expect(find.textContaining('Family'), findsOneWidget);
    expect(find.text('BIG SALE'), findsOneWidget);
    expect(find.textContaining('promo'), findsOneWidget);
    await tester.tap(find.byKey(MessageTile.alwaysShowKey));
    expect(tapped, isTrue);
  });

  testWidgets('message tile flags messages the AI could not check', (tester) async {
    final j = messageJson(4)..['ai_status'] = 'unavailable';
    await tester.pumpWidget(wrap(MessageTile(message: StoredMessage.fromJson(j))));
    expect(find.textContaining('not checked'), findsOneWidget);
    expect(find.byKey(MessageTile.alwaysShowKey), findsNothing);
  });

  testWidgets('home: tabs show inbox, hidden, contacts; contact policy can be changed', (tester) async {
    final backend = FakeBackend();
    final c = InboxController(SieveApi('https://h', 't', client: backend.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));

    expect(find.text('second'), findsOneWidget);
    expect(find.text('first'), findsOneWidget);

    await tester.tap(find.text('Hidden'));
    await tester.pumpAndSettle();
    expect(find.text('SALE'), findsOneWidget);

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

  testWidgets('setup pre-fills the server URL (web: the page origin), saved config wins', (tester) async {
    String urlField() => tester.widget<TextField>(find.descendant(of: find.byKey(SetupScreen.urlKey), matching: find.byType(TextField))).controller!.text;

    await tester.pumpWidget(MaterialApp(home: SetupScreen(onSave: (_) {}, defaultUrl: 'https://inbox.example.com')));
    expect(urlField(), 'https://inbox.example.com');

    await tester.pumpWidget(MaterialApp(
        home: SetupScreen(
            key: UniqueKey(),
            onSave: (_) {},
            defaultUrl: 'https://inbox.example.com',
            initial: const ServerConfig(url: 'https://saved.example.com', token: ''))));
    expect(urlField(), 'https://saved.example.com');
  });

  test('outside a browser there is no page origin to suggest', () {
    expect(defaultServerUrl(), isNull);
  });

  testWidgets('setup offers a demo without a server', (tester) async {
    var demo = false;
    await tester.pumpWidget(MaterialApp(home: SetupScreen(onSave: (_) {}, onDemo: () => demo = true)));
    await tester.tap(find.byKey(SetupScreen.demoKey));
    expect(demo, isTrue);
  });

  testWidgets('home shows a demo badge in demo mode', (tester) async {
    final c = InboxController(SieveApi('https://h', 't', client: FakeBackend().client));
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {}, demo: true)));
    expect(find.text('DEMO'), findsOneWidget);
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    expect(find.text('DEMO'), findsNothing);
  });
}
