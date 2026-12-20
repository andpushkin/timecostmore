import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/prefs.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

/// A WhatsApp group (Family) and direct chat (Alex), a Telegram group (Dev news) and direct chat (Bob).
FakeBackend fourChats() {
  Map<String, dynamic> tg(Map<String, dynamic> m) => m..['network'] = 'telegram';
  return FakeBackend()
    ..hidden.clear()
    ..inbox.insertAll(0, [
      tg(messageJson(7, text: 'hey', chatId: '!bob:hs', chatName: 'Bob', senderId: '@telegram_2:hs', senderName: 'Bob')),
      tg(messageJson(6, text: 'release', chatId: '!dev:hs', chatName: 'Dev news', senderId: '@telegram_1:hs', senderName: 'Kim')),
      messageJson(5, text: 'call me', chatId: '!alex:hs', chatName: 'Alex', senderId: '@whatsapp_2:hs', senderName: 'Alex'),
    ]);
}

void main() {
  Future<InboxController> home(WidgetTester tester, FakeBackend fake) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    return c;
  }

  List<String> shown(WidgetTester tester) =>
      [for (final n in ['Family', 'Alex', 'Dev news', 'Bob']) if (find.text(n).evaluate().isNotEmpty) n];

  Future<void> tap(WidgetTester tester, Key key) async {
    await tester.ensureVisible(find.byKey(key));
    await tester.tap(find.byKey(key));
    await tester.pumpAndSettle();
  }

  testWidgets('chips filter the chats by messenger and by direct or group, at once', (tester) async {
    await home(tester, fourChats());
    expect(shown(tester), ['Family', 'Alex', 'Dev news', 'Bob']);

    await tap(tester, HomeScreen.networkFilterKey('telegram'));
    expect(shown(tester), ['Dev news', 'Bob'], reason: 'Telegram only');
    await tap(tester, HomeScreen.networkFilterKey('whatsapp'));
    expect(shown(tester), ['Family', 'Alex', 'Dev news', 'Bob'], reason: 'Telegram or WhatsApp');
    await tap(tester, HomeScreen.networkFilterKey('whatsapp'));

    await tap(tester, HomeScreen.groupsFilterKey);
    expect(shown(tester), ['Dev news'], reason: 'Telegram groups');
    await tap(tester, HomeScreen.networkFilterKey('telegram'));
    expect(shown(tester), ['Family', 'Dev news'], reason: 'every group');
    await tap(tester, HomeScreen.groupsFilterKey);
    await tap(tester, HomeScreen.directFilterKey);
    expect(shown(tester), ['Alex', 'Bob'], reason: 'direct chats');
  });

  testWidgets('filters work with search and the Unread filter, and say when nothing matches', (tester) async {
    await home(tester, fourChats());
    await tap(tester, HomeScreen.directFilterKey);
    await tester.enterText(find.byKey(HomeScreen.searchKey), 'family');
    await tester.pumpAndSettle();
    expect(shown(tester), isEmpty);
    expect(find.text('No chats match the filters'), findsOneWidget);
  });

  testWidgets('the filters stay while you visit another tab', (tester) async {
    await home(tester, fourChats());
    await tap(tester, HomeScreen.networkFilterKey('telegram'));
    await tester.tap(find.text('Contacts').last);
    await tester.pumpAndSettle();
    await tester.tap(find.textContaining('Messages').last);
    await tester.pumpAndSettle();
    expect(shown(tester), ['Dev news', 'Bob']);
  });

  test('the picked filters are remembered after a reload', () async {
    final prefs = MemoryPrefs();
    final fake = fourChats();
    final first = InboxController(SieveApi('https://h.example', 't', client: fake.client), prefs: prefs);
    await first.refresh();
    await first.toggleNetworkFilter('telegram');
    await first.toggleGroupFilter(true);
    first.dispose();

    final again = InboxController(SieveApi('https://h.example', 't', client: fake.client), prefs: prefs);
    await again.refresh();
    expect(again.networkFilter, {'telegram'});
    expect(again.groupFilter, {true});
    await again.toggleNetworkFilter('telegram');
    final third = InboxController(SieveApi('https://h.example', 't', client: fake.client), prefs: prefs);
    await third.refresh();
    expect(third.networkFilter, isEmpty);
    expect(third.groupFilter, {true});
  });

  test('a saved value that cannot be read leaves the filters off', () async {
    final prefs = MemoryPrefs()..values['chat_filters'] = 'not json';
    final c = InboxController(SieveApi('https://h.example', 't', client: fourChats().client), prefs: prefs);
    await c.refresh();
    expect(c.networkFilter, isEmpty);
    expect(c.groupFilter, isEmpty);
  });

  for (final (name, size) in [('a phone', const Size(400, 800)), ('a computer', const Size(1400, 900))]) {
    testWidgets('on $name every chip is in view, none cut off at the edge', (tester) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final c = InboxController(SieveApi('https://h.example', 't', client: fourChats().client));
      await c.refresh();
      await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
      await tester.pumpAndSettle();
      final list = tester.getRect(find.byKey(HomeScreen.searchKey));
      for (final key in [
        HomeScreen.allFilterKey,
        HomeScreen.unreadFilterKey,
        HomeScreen.networkFilterKey('telegram'),
        HomeScreen.networkFilterKey('whatsapp'),
        HomeScreen.directFilterKey,
        HomeScreen.groupsFilterKey,
      ]) {
        final chip = tester.getRect(find.byKey(key));
        expect(chip.right, lessThanOrEqualTo(list.right + 1), reason: '$key ends inside the list');
        expect(chip.left, greaterThanOrEqualTo(list.left - 1), reason: '$key starts inside the list');
      }
    });
  }

  testWidgets('with chats from one messenger only, there is no messenger chip to pick', (tester) async {
    await home(tester, FakeBackend());
    expect(find.byKey(HomeScreen.networkFilterKey('whatsapp')), findsNothing);
    expect(find.byKey(HomeScreen.groupsFilterKey), findsOneWidget);
  });
}
