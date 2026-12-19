import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  test('settings from an older server get the default context of 3', () {
    final s = Settings.fromJson({'default_policy': 'ai', 'ai_instructions': ''});
    expect(s.aiContext, 3);
    expect(const Settings(defaultPolicy: Policy.ai, aiInstructions: '', aiContext: 5).toJson()['ai_context'], 5);
  });

  Future<void> settingsTab(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.byKey(HomeScreen.contextKey), 200, scrollable: find.byType(Scrollable).last);
    await tester.ensureVisible(find.byKey(HomeScreen.contextKey));
    await tester.pumpAndSettle();
  }

  testWidgets('how many earlier messages the AI sees is chosen and saved', (tester) async {
    final fake = FakeBackend()..settings = {'default_policy': 'ai', 'ai_instructions': 'only urgent', 'ai_context': 3};
    await settingsTab(tester, fake);
    expect(find.text('Earlier messages the AI sees'), findsOneWidget);
    expect(find.text('Last 3 messages'), findsOneWidget);
    await tester.tap(find.byKey(HomeScreen.contextKey));
    await tester.pumpAndSettle();
    await tester.tap(find.text('None: only the new message').last);
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.text('Save'), 200, scrollable: find.byType(Scrollable).last);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(fake.settings, {'default_policy': 'ai', 'ai_instructions': 'only urgent', 'ai_context': 0});
  });

  testWidgets('a read-only view cannot change it', (tester) async {
    final fake = FakeBackend()..readOnly = true;
    await settingsTab(tester, fake);
    final dropdown = tester.widget<DropdownButton<int>>(
        find.descendant(of: find.byKey(HomeScreen.contextKey), matching: find.byType(DropdownButton<int>)));
    expect(dropdown.onChanged, isNull);
  });
}
