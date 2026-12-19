import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/push.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

class FakePush implements PushService {
  bool allow = true;
  bool deleted = false;
  PushConfig? startedWith;

  @override
  bool get supported => true;

  @override
  Future<bool> askPermission() async => allow;

  @override
  Future<String> token(PushConfig config) async {
    startedWith = config;
    return 'phone-token';
  }

  @override
  Future<void> deleteToken() async => deleted = true;
}

const firebase = {'api_key': 'AIza', 'app_id': '1:2:android:3', 'sender_id': '2', 'project_id': 'p'};

void main() {
  late FakeBackend fake;
  late FakePush push;

  Future<InboxController> signedIn() async {
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), push: push);
    await c.refresh();
    return c;
  }

  setUp(() {
    fake = FakeBackend()..pushConfig = firebase;
    push = FakePush();
  });

  test('a phone registers for push with the settings the server gives', () async {
    final c = await signedIn();
    await c.setUpPush();
    expect(c.pushStatus, PushStatus.on);
    expect((push.startedWith!.appId, push.startedWith!.senderId, push.startedWith!.projectId), ('1:2:android:3', '2', 'p'));
    expect(fake.pushTokens, ['phone-token']);
  });

  test('signing out stops pushes to this phone', () async {
    final c = await signedIn();
    await c.setUpPush();
    await c.signOut();
    expect(fake.pushTokens, isEmpty);
    expect(push.deleted, isTrue);
    expect(fake.loggedOut, isTrue);
  });

  test('without push on the server, or without permission, nothing is registered', () async {
    fake.pushConfig = null;
    var c = await signedIn();
    await c.setUpPush();
    expect(c.pushStatus, PushStatus.serverOff);
    fake.pushConfig = firebase;
    push.allow = false;
    c = await signedIn();
    await c.setUpPush();
    expect(c.pushStatus, PushStatus.blocked);
    expect(fake.pushTokens, isEmpty);
    expect(push.startedWith, isNull);
  });

  test('a read-only view never registers the phone', () async {
    fake.readOnly = true;
    final c = await signedIn();
    await c.setUpPush();
    expect(c.pushStatus, PushStatus.none);
    expect(fake.pushTokens, isEmpty);
  });

  testWidgets('Settings says where push stands and can try again', (tester) async {
    push.allow = false;
    final c = await signedIn();
    await c.setUpPush();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.byKey(HomeScreen.pushKey), 200, scrollable: find.byType(Scrollable).last);
    expect(find.text(PushStatus.blocked.label), findsOneWidget);
    push.allow = true;
    tester.widget<TextButton>(find.ancestor(of: find.text('Try again'), matching: find.byType(TextButton))).onPressed!();
    await tester.pumpAndSettle();
    expect(find.text(PushStatus.on.label), findsOneWidget);
    expect(fake.pushTokens, ['phone-token']);
  });
}
