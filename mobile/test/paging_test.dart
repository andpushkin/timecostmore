import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  /// A fake whose inbox holds [n] messages, ids n..1 (newest first).
  FakeBackend withInbox(int n) => FakeBackend()
    ..inbox
        .replaceRange(0, 2, [for (var id = n; id >= 1; id--) messageJson(id, text: 'm$id')]);

  Future<InboxController> home(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    return c;
  }

  test('a short first page means there is nothing older', () async {
    final c = InboxController(SieveApi('https://h.example', 't', client: withInbox(3).client));
    await c.refresh();
    expect(c.hasOlder(Folder.inbox), isFalse);
  });

  test('a full page offers older ones, until a short page comes back', () async {
    final c = InboxController(SieveApi('https://h.example', 't', client: withInbox(InboxController.pageSize + 3).client));
    await c.refresh();
    expect(c.inbox, hasLength(InboxController.pageSize));
    expect(c.hasOlder(Folder.inbox), isTrue);
    await c.loadMore(Folder.inbox);
    expect(c.inbox, hasLength(InboxController.pageSize + 3));
    expect(c.inbox.last.id, 1);
    expect(c.hasOlder(Folder.inbox), isFalse);
  });

  testWidgets('with everything loaded, the list says so instead of a button that does nothing', (tester) async {
    await home(tester, withInbox(2));
    expect(find.text('Load older'), findsNothing);
    expect(find.text('No older messages'), findsOneWidget);
  });
}
