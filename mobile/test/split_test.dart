import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/prefs.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  Future<InboxController> home(WidgetTester tester, Prefs prefs) async {
    tester.view.physicalSize = const Size(1400, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final c = InboxController(SieveApi('https://h.example', 't', client: FakeBackend().client), prefs: prefs);
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    return c;
  }

  double listWidth(WidgetTester tester) => tester.getSize(find.byKey(HomeScreen.listPaneKey)).width;

  testWidgets('the border between the chat list and the chat can be dragged, and the width is remembered', (tester) async {
    final prefs = MemoryPrefs();
    await home(tester, prefs);
    final start = listWidth(tester);
    await tester.drag(find.byKey(HomeScreen.splitterKey), const Offset(150, 0));
    await tester.pumpAndSettle();
    expect(listWidth(tester), closeTo(start + 150, 1));

    await tester.pumpWidget(const SizedBox());
    await home(tester, prefs);
    expect(listWidth(tester), closeTo(start + 150, 1), reason: 'after a reload');
  });

  testWidgets('the list never gets too narrow, nor the chat', (tester) async {
    await home(tester, MemoryPrefs());
    await tester.drag(find.byKey(HomeScreen.splitterKey), const Offset(-1000, 0));
    await tester.pumpAndSettle();
    expect(listWidth(tester), HomeScreen.minListWidth);
    await tester.drag(find.byKey(HomeScreen.splitterKey), const Offset(2000, 0));
    await tester.pumpAndSettle();
    final chat = tester.getSize(find.byKey(HomeScreen.welcomeKey)).width;
    expect(chat, greaterThanOrEqualTo(HomeScreen.minChatWidth - 1));
  });

  testWidgets('a double click on the border goes back to the automatic width', (tester) async {
    final prefs = MemoryPrefs();
    await home(tester, prefs);
    final start = listWidth(tester);
    await tester.drag(find.byKey(HomeScreen.splitterKey), const Offset(120, 0));
    await tester.pumpAndSettle();
    final splitter = find.byKey(HomeScreen.splitterKey);
    await tester.tap(splitter, kind: PointerDeviceKind.mouse);
    await tester.pump(kDoubleTapMinTime);
    await tester.tap(splitter, kind: PointerDeviceKind.mouse);
    await tester.pumpAndSettle();
    expect(listWidth(tester), closeTo(start, 1));
    await tester.pumpWidget(const SizedBox());
    await home(tester, prefs);
    expect(listWidth(tester), closeTo(start, 1), reason: 'the automatic width is what is remembered');
  });
}
