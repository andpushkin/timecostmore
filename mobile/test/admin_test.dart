import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  Future<void> home(WidgetTester tester, FakeBackend fake, {void Function(AuthSession)? onView, VoidCallback? onBack}) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {}, onViewAccount: onView, onBackToOwn: onBack)));
    await tester.pumpAndSettle();
  }

  Future<void> openSettings(WidgetTester tester) async {
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
  }

  testWidgets('the super account lists every account and opens one read-only', (tester) async {
    AuthSession? viewed;
    await home(tester, FakeBackend()..admin = true, onView: (s) => viewed = s);
    await openSettings(tester);
    await tester.tap(find.text('All accounts'));
    await tester.pumpAndSettle();
    expect(find.text('ann@x.io'), findsWidgets);
    expect(find.text('u@x.io'), findsOneWidget);
    await tester.tap(find.text('u@x.io'));
    await tester.pumpAndSettle();
    expect(viewed?.token, 'view-2');
    expect((viewed?.account.email, viewed?.account.readOnly), ('u@x.io', true));
  });

  testWidgets('other accounts have no "All accounts"', (tester) async {
    await home(tester, FakeBackend());
    await openSettings(tester);
    expect(find.text('All accounts'), findsNothing);
  });

  testWidgets('a read-only view says so and leads back to your own account', (tester) async {
    var back = false;
    await home(tester, FakeBackend()
      ..admin = true
      ..readOnly = true, onBack: () => back = true);
    expect(find.textContaining('read-only'), findsOneWidget);
    await openSettings(tester);
    expect(find.text('All accounts'), findsNothing, reason: 'a view has no admin powers');
    await tester.tap(find.text('Back to my account').first);
    expect(back, isTrue);
  });

  testWidgets('a read-only view offers nothing to change', (tester) async {
    await home(tester, FakeBackend()..readOnly = true);
    Future<void> tab(String name) async {
      await tester.tap(find.text(name));
      await tester.pumpAndSettle();
    }

    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    await tester.tap(find.textContaining('hidden by AI'));
    await tester.pumpAndSettle();
    expect(find.text('SALE'), findsOneWidget);
    expect(find.text('Always show this sender'), findsNothing);
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tab('Contacts');
    final pickers = tester.widgetList<SegmentedButton<int>>(find.byType(SegmentedButton<int>));
    expect(pickers, isNotEmpty);
    expect(pickers.every((p) => p.onSelectionChanged == null), isTrue, reason: 'rules can be seen, not changed');
    await tab('Accounts');
    expect(find.byKey(const Key('connect-whatsapp')), findsNothing);
    expect(find.text('Disconnect'), findsNothing);
    await tab('Settings');
    expect(find.text('Save'), findsNothing);
    expect(find.byKey(HomeScreen.forwarderKey), findsNothing);
    expect(tester.widget<TextField>(find.byKey(HomeScreen.instructionsKey)).readOnly, isTrue);
  });
}
