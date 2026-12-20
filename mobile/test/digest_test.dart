import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/notifier.dart';
import 'package:sieve_inbox/src/ui/chat_screen.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

class FakeNotifier implements Notifier {
  final shown = <(String, String)>[];
  bool allowed = true;

  @override
  bool get supported => true;

  @override
  bool get enabled => allowed;

  @override
  Future<bool> enable() async => allowed = true;

  @override
  void show(String title, String body) => shown.add((title, body));
}

Map<String, dynamic> digestJson({String summary = 'Mom asks about dinner', String urgency = 'high', int toId = 2}) => {
      'id': 1,
      'network': 'whatsapp',
      'chat_id': '!room:hs',
      'summary': summary,
      'urgency': urgency,
      'to_id': toId,
      'created_at': DateTime.now().millisecondsSinceEpoch,
    };

String sse(String event, Map<String, dynamic> data, {required bool notify}) =>
    'event: $event\ndata: ${jsonEncode({...data, 'notify': notify})}\n\n';

void main() {
  test('a chat carries its settings and summary; an older server means defaults', () {
    final j = {
      'network': 'whatsapp',
      'chat_id': '!room:hs',
      'chat_name': 'Family',
      'last': messageJson(2),
      'count': 2,
      'unread': 0,
    };
    final old = Conversation.fromJson(j);
    expect((old.digestHours, old.notify, old.digest), (0, NotifyLevel.all, null));
    final c = Conversation.fromJson({...j, 'group': true, 'digest_hours': 4, 'notify': 'high', 'digest': digestJson()});
    expect((c.isGroup, c.digestHours, c.notify), (true, 4, NotifyLevel.high));
    expect((c.digest!.summary, c.digest!.urgency), ('Mom asks about dinner', Urgency.high));
    expect(StoredMessage.fromJson({...messageJson(1), 'urgency': 'medium'}).urgency, Urgency.medium);
    expect(StoredMessage.fromJson({...messageJson(1), 'ai_status': 'digest'}).awaitsSummary, isTrue);
  });

  test('notify levels', () {
    expect(NotifyLevel.high.allows(Urgency.medium), isFalse);
    expect(NotifyLevel.medium.allows(null), isTrue, reason: 'unrated counts as medium');
    expect(NotifyLevel.never.allows(Urgency.high), isFalse);
  });

  test('live() yields messages and summaries with whether they notify', () async {
    final fake = FakeBackend()
      ..sseBody = sse('message', messageJson(7, text: 'live!'), notify: true) + sse('digest', digestJson(), notify: false);
    final got = await SieveApi('https://h', 't', client: fake.client).live().toList();
    expect((got[0].message!.text, got[0].notify), ('live!', true));
    expect((got[1].digest!.summary, got[1].notify), ('Mom asks about dinner', false));
  });

  group('notifications', () {
    late FakeBackend fake;
    late FakeNotifier notifier;
    late InboxController c;

    setUp(() async {
      fake = FakeBackend();
      notifier = FakeNotifier();
      c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: notifier);
      await c.refresh();
    });

    test('only what the server marks notifies', () async {
      fake.sseBody = sse('message', messageJson(8, text: 'chatter'), notify: false) +
          sse('message', messageJson(9, text: 'call me now'), notify: true);
      await c.runLiveOnce();
      expect(notifier.shown, [('Family', 'Mom: call me now')]);
    });

    test('a summary pins to its chat and may notify', () async {
      fake.sseBody = sse('digest', digestJson(), notify: true);
      await c.runLiveOnce();
      expect(c.conversations.first.digest!.summary, 'Mom asks about dinner');
      expect(notifier.shown, [('Family: summary', 'Mom asks about dinner')]);
    });

    test('nothing notifies for the chat on screen, without permission, or in a read-only view', () async {
      await c.openChat(c.conversations.first);
      fake.sseBody = sse('message', messageJson(9, text: 'seen already'), notify: true);
      await c.runLiveOnce();
      c.closeChat();
      notifier.allowed = false;
      fake.sseBody = sse('message', messageJson(10, text: 'not allowed'), notify: true);
      await c.runLiveOnce();
      notifier.allowed = true;
      fake.readOnly = true;
      await c.refresh();
      fake.sseBody = sse('message', messageJson(11, text: 'not mine'), notify: true);
      await c.runLiveOnce();
      expect(notifier.shown, isEmpty);
    });
  });

  Future<InboxController> openFamily(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    return c;
  }

  /// Family as a summarized group: messages 1 and 2 covered by summary 1.
  FakeBackend summarized() {
    final fake = FakeBackend()
      ..hidden.clear()
      ..digests['whatsapp|!room:hs'] = (digestJson()
        ..['from_id'] = 1
        ..['count'] = 2)
      ..chatSettings['whatsapp|!room:hs'] = {'digest_hours': 2, 'notify': 'high'};
    for (final m in fake.inbox) {
      m['ai_status'] = 'digest';
    }
    return fake;
  }

  testWidgets('a summary stands in for the messages it covers, and in the chat list', (tester) async {
    final c = InboxController(SieveApi('https://h', 't', client: summarized().client), notifier: FakeNotifier());
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    expect(find.text('Mom asks about dinner'), findsOneWidget, reason: 'the summary is the preview when it covers the latest message');
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.byType(SummaryRow), findsOneWidget);
    expect(find.text('Urgent'), findsOneWidget);
    expect(find.textContaining('AI summary after 1 h of quiet, within 2 h'), findsWidgets);
    expect(find.text('first'), findsNothing, reason: 'covered by the summary');
    await tester.tap(find.text('Show all 2 messages'));
    await tester.pumpAndSettle();
    expect(find.text('first'), findsOneWidget);
    expect(find.text('second'), findsOneWidget);
    expect(tester.getTopLeft(find.text('Mom asks about dinner')).dy, lessThan(tester.getTopLeft(find.text('first')).dy));
  });

  testWidgets('messages waiting for the next summary show as they are', (tester) async {
    final fake = summarized()..inbox.insert(0, messageJson(5, text: 'and dessert?')..['ai_status'] = 'digest');
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    expect(find.text('Mom: and dessert?'), findsOneWidget, reason: 'the summary is older than the latest message');
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    expect(find.text('and dessert?'), findsOneWidget);
    expect(find.text('first'), findsNothing);
    expect(find.byType(SummaryRow), findsOneWidget);
  });

  test('a summary arriving live joins the open chat', () async {
    final fake = summarized()..digests.clear();
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: FakeNotifier());
    await c.refresh();
    await c.openChat(c.conversations.first);
    expect(c.thread!.digests, isEmpty);
    fake.sseBody = sse('digest', digestJson()..['from_id'] = 1, notify: false);
    await c.runLiveOnce();
    expect(c.thread!.digests.single.summary, 'Mom asks about dinner');
  });

  testWidgets('the chat settings change how the AI treats the chat and when it notifies', (tester) async {
    final fake = FakeBackend();
    final c = await openFamily(tester, fake);
    await tester.tap(find.byKey(ChatScreen.settingsKey));
    await tester.pumpAndSettle();
    expect(find.text('Summary after an hour of quiet, or within 4 hours'), findsOneWidget);
    expect(find.text('Summary every hour'), findsOneWidget);
    await tester.tap(find.byKey(ChatSettingsSheet.digestKey(1)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(ChatSettingsSheet.notifyKey(NotifyLevel.medium)));
    await tester.pumpAndSettle();
    expect(fake.chatSettings['whatsapp|!room:hs'], {'network': 'whatsapp', 'chat_id': '!room:hs', 'digest_hours': 1, 'notify': 'medium'});
    expect((c.conversations.first.digestHours, c.conversations.first.notify), (1, NotifyLevel.medium));
    expect(find.textContaining('Messages waiting for a summary never notify'), findsOneWidget);
    expect(find.textContaining('each summary waits longer: 8 h, 16 h, 24 h, 2 days, then a week'), findsOneWidget);
  });

  testWidgets('a read-only view can see a chat’s settings but not change them', (tester) async {
    final fake = FakeBackend()..readOnly = true;
    await openFamily(tester, fake);
    await tester.tap(find.byKey(ChatScreen.settingsKey));
    await tester.pumpAndSettle();
    expect(find.text('Read-only view: settings can’t be changed'), findsOneWidget);
    await tester.tap(find.byKey(ChatSettingsSheet.digestKey(1)));
    await tester.pumpAndSettle();
    expect(fake.chatSettings, isEmpty);
  });

  testWidgets('Settings offers to turn on notifications where the platform has them', (tester) async {
    final fake = FakeBackend();
    final notifier = FakeNotifier()..allowed = false;
    final c = InboxController(SieveApi('https://h', 't', client: fake.client), notifier: notifier);
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.byKey(HomeScreen.notificationsKey), 200, scrollable: find.byType(Scrollable).last);
    await tester.ensureVisible(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    expect(notifier.enabled, isTrue);
    expect(find.text('Turn on'), findsNothing);
  });
}
