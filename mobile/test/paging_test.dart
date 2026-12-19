import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

void main() {
  /// A fake whose Family chat holds [n] messages, ids n..1 (newest first).
  FakeBackend withChat(int n) => FakeBackend()
    ..inbox.replaceRange(0, 2, [for (var id = n; id >= 1; id--) messageJson(id, text: 'm$id')]);

  test('a short chat has nothing older', () async {
    final c = InboxController(SieveApi('https://h.example', 't', client: withChat(3).client));
    await c.refresh();
    await c.openChat(c.inboxChats.single, Folder.inbox);
    expect(c.thread!.messages, hasLength(3));
    expect(c.thread!.hasOlder, isFalse);
  });

  test('a long chat loads a page, then older ones until a short page comes back', () async {
    final c = InboxController(SieveApi('https://h.example', 't', client: withChat(InboxController.pageSize + 3).client));
    await c.refresh();
    await c.openChat(c.inboxChats.single, Folder.inbox);
    expect(c.thread!.messages, hasLength(InboxController.pageSize));
    expect(c.thread!.hasOlder, isTrue);
    await c.loadOlderInChat();
    expect(c.thread!.messages, hasLength(InboxController.pageSize + 3));
    expect(c.thread!.messages.last.id, 1);
    expect(c.thread!.hasOlder, isFalse);
  });

  testWidgets('a long chat offers older messages at the top', (tester) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: withChat(InboxController.pageSize + 3).client));
    await c.refresh();
    await tester.pumpWidget(MaterialApp(home: HomeScreen(controller: c, onSignOut: () {})));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.text('Load older'), 300, scrollable: find.byType(Scrollable).first);
    await tester.tap(find.text('Load older'));
    await tester.pumpAndSettle();
    expect(c.thread!.messages, hasLength(InboxController.pageSize + 3));
    expect(find.text('Load older'), findsNothing);
  });
}
