import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/auth_challenge.dart';
import 'package:sieve_inbox/src/config_store.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';
import 'package:sieve_inbox/src/ui/signin_screen.dart';

import 'fixtures.dart';

void main() {
  Widget signIn(FakeBackend fake, {required void Function(ServerConfig) onSignedIn, Future<String?> Function(String)? google}) =>
      MaterialApp(
        home: SignInScreen(
          server: 'https://s.example',
          onSignedIn: onSignedIn,
          apiFor: (url) => SieveApi(url, '', client: fake.client),
          googleSignIn: google,
          onDemo: () {},
        ),
      );

  Future<void> fill(WidgetTester t, Key key, String text) => t.enterText(find.byKey(key), text);

  testWidgets('sign in with email and password', (tester) async {
    final fake = FakeBackend();
    ServerConfig? done;
    await tester.pumpWidget(signIn(fake, onSignedIn: (c) => done = c));
    await fill(tester, SignInScreen.emailKey, 'ann@x.io');
    await fill(tester, SignInScreen.passwordKey, 'nope-nope-nope');
    await tester.tap(find.byKey(SignInScreen.submitKey));
    await tester.pumpAndSettle();
    expect(find.text('Wrong email or password'), findsOneWidget);
    expect(done, isNull);

    await fill(tester, SignInScreen.passwordKey, 'password-123');
    await tester.tap(find.byKey(SignInScreen.submitKey));
    await tester.pumpAndSettle();
    expect((done?.url, done?.token), ('https://s.example', 'sess-1'));
  });

  testWidgets('create an account', (tester) async {
    final fake = FakeBackend();
    ServerConfig? done;
    await tester.pumpWidget(signIn(fake, onSignedIn: (c) => done = c));
    await tester.tap(find.byKey(SignInScreen.modeKey));
    await tester.pumpAndSettle();
    expect(find.byKey(SignInScreen.nameKey), findsOneWidget);
    await fill(tester, SignInScreen.emailKey, 'taken@x.io');
    await fill(tester, SignInScreen.passwordKey, 'short');
    await tester.tap(find.byKey(SignInScreen.submitKey));
    await tester.pumpAndSettle();
    expect(find.textContaining('at least 10'), findsOneWidget, reason: 'checked before asking the server');

    await fill(tester, SignInScreen.passwordKey, 'password-123');
    await tester.tap(find.byKey(SignInScreen.submitKey));
    await tester.pumpAndSettle();
    expect(find.text('An account with this email already exists'), findsOneWidget);

    await fill(tester, SignInScreen.emailKey, 'new@x.io');
    await tester.tap(find.byKey(SignInScreen.submitKey));
    await tester.pumpAndSettle();
    expect(done?.token, 'sess-new');
  });

  testWidgets('continue with Google', (tester) async {
    final fake = FakeBackend();
    ServerConfig? done;
    String? opened;
    await tester.pumpWidget(signIn(fake,
        onSignedIn: (c) => done = c, google: (url) async {
      opened = url;
      return 'good';
    }));
    await tester.tap(find.byKey(SignInScreen.googleKey));
    await tester.pumpAndSettle();
    final start = Uri.parse(opened!);
    expect(start.toString(), startsWith('https://s.example/v1/auth/google/start?client=app&challenge='));
    expect(done?.token, 'sess-g');
    expect(challengeFor(fake.exchangeVerifier!), start.queryParameters['challenge'],
        reason: 'the code is exchanged with the verifier whose hash started the sign-in');
  });

  testWidgets('the server address is built in: not shown, not editable', (tester) async {
    await tester.pumpWidget(signIn(FakeBackend(), onSignedIn: (_) {}));
    await tester.pumpAndSettle();
    expect(find.textContaining('s.example'), findsNothing);
    expect(find.text('Server'), findsNothing);
    expect(find.byType(TextField), findsNWidgets(2), reason: 'only email and password');
  });

  testWidgets('no Google button when the server has no Google sign-in', (tester) async {
    final fake = FakeBackend()..google = false;
    await tester.pumpWidget(signIn(fake, onSignedIn: (_) {}));
    await tester.pumpAndSettle();
    expect(find.byKey(SignInScreen.googleKey), findsNothing);
    expect(find.byKey(SignInScreen.submitKey), findsOneWidget);
  });

  testWidgets('the public sign-in is only "Sign in with Google": no password, no new account, no demo', (tester) async {
    final fake = FakeBackend();
    ServerConfig? done;
    await tester.pumpWidget(MaterialApp(
      home: SignInScreen(
        server: 'https://s.example',
        passwordLogin: false,
        onSignedIn: (c) => done = c,
        apiFor: (url) => SieveApi(url, '', client: fake.client),
        googleSignIn: (url) async => 'good',
        onDemo: () {},
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.byType(TextField), findsNothing);
    expect(find.byKey(SignInScreen.submitKey), findsNothing);
    expect(find.byKey(SignInScreen.modeKey), findsNothing);
    expect(find.byKey(SignInScreen.demoKey), findsNothing);
    expect(find.text('Sign in with Google'), findsOneWidget);
    await tester.tap(find.byKey(SignInScreen.googleKey));
    await tester.pumpAndSettle();
    expect(done?.token, 'sess-g');
  });

  testWidgets('the public sign-in says so when the server has no Google sign-in', (tester) async {
    final fake = FakeBackend()..google = false;
    await tester.pumpWidget(MaterialApp(
      home: SignInScreen(
        server: 'https://s.example',
        passwordLogin: false,
        onSignedIn: (_) {},
        apiFor: (url) => SieveApi(url, '', client: fake.client),
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.byKey(SignInScreen.googleKey), findsNothing);
    expect(find.textContaining('not available'), findsOneWidget);
  });

  testWidgets('sign-in offers the demo', (tester) async {
    var demo = false;
    await tester.pumpWidget(MaterialApp(home: SignInScreen(server: 'https://s.example', onSignedIn: (_) {}, onDemo: () => demo = true)));
    await tester.tap(find.byKey(SignInScreen.demoKey));
    expect(demo, isTrue);
  });

  Future<InboxController> home(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    return c;
  }

  testWidgets('accounts: connect WhatsApp with a QR code', (tester) async {
    final fake = FakeBackend();
    await home(tester, fake);
    await tester.tap(find.text('Accounts'));
    await tester.pumpAndSettle();
    expect(find.text('WhatsApp'), findsOneWidget);
    expect(find.text('Not connected'), findsOneWidget);
    expect(find.textContaining('Connected'), findsWidgets);

    await tester.tap(find.byKey(const Key('connect-whatsapp')));
    await tester.pumpAndSettle();
    expect(find.text('Pairing code'), findsOneWidget, reason: 'methods offered');
    fake.networks[0]['logins'] = ['4915'];
    await tester.tap(find.text('QR code'));
    await tester.pump();
    await tester.pump();
    expect(find.byType(QrImageView), findsOneWidget);
    expect(find.text('Scan the QR code'), findsOneWidget);
    await tester.pumpAndSettle();
    expect(find.text('WhatsApp is connected'), findsOneWidget);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    expect(find.text('Not connected'), findsNothing, reason: 'list refreshed after connecting');
  });

  testWidgets('accounts: a wrong code keeps the form, with the error', (tester) async {
    final fake = FakeBackend();
    await home(tester, fake);
    await tester.tap(find.text('Accounts'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('connect-telegram')));
    await tester.pumpAndSettle();
    const field = Key('field-fi.mau.telegram.login.code');
    await tester.enterText(find.byKey(field), '000');
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Invalid code'), findsOneWidget);
    expect(find.byKey(field), findsOneWidget, reason: 'the same step stays, so Telegram does not send a new code');
    expect(fake.cancelled, isEmpty);

    await tester.enterText(find.byKey(field), '12345');
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Telegram is connected'), findsOneWidget);
  });

  testWidgets('contacts: block a whole chat', (tester) async {
    final fake = FakeBackend();
    final c = await home(tester, fake);
    await tester.tap(find.text('Contacts'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Chats'));
    await tester.pumpAndSettle();
    expect(find.text('Family'), findsOneWidget);
    await tester.tap(find.descendant(of: find.byKey(const Key('chat-!room:hs')), matching: find.text('Block')));
    await tester.pumpAndSettle();
    expect(fake.rules.single['scope'], 'chat');
    expect(c.policyForChat(c.chats.first), isNotNull);
  });

  testWidgets('settings: create a forwarder token', (tester) async {
    final fake = FakeBackend();
    await home(tester, fake);
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(find.text('ann@x.io'), findsOneWidget);
    await tester.scrollUntilVisible(find.byKey(HomeScreen.forwarderKey), 200, scrollable: find.byType(Scrollable).last);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(HomeScreen.forwarderKey));
    await tester.pumpAndSettle();
    expect(find.text('fwd-123'), findsOneWidget);
  });

  testWidgets('opens on Accounts when nothing is connected yet', (tester) async {
    final fake = FakeBackend();
    fake.networks[1]['logins'] = <String>[];
    await home(tester, fake);
    expect(find.byKey(const Key('connect-whatsapp')), findsOneWidget);
  });
}
