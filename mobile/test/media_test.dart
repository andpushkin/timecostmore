import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/api.dart';
import 'package:sieve_inbox/src/controller.dart';
import 'package:sieve_inbox/src/ui/home_screen.dart';

import 'fixtures.dart';

/// A 1×1 PNG.
final png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
);

/// Family with Mom's photo (id 9, captioned "beach") as the newest message.
FakeBackend withPhoto({String text = '[image] beach'}) => FakeBackend()
  ..inbox.insert(0, {...messageJson(9, text: text), 'external_id': r'$photo'})
  ..media[9] = png
  ..thumbs[9] = png;

void main() {
  Future<InboxController> home(WidgetTester tester, FakeBackend fake) async {
    final c = InboxController(SieveApi('https://h.example', 't', client: fake.client));
    await c.refresh();
    await tester.pumpWidget(
      MaterialApp(
        home: HomeScreen(controller: c, onSignOut: () {}),
      ),
    );
    await tester.pumpAndSettle();
    return c;
  }

  Future<void> openFamily(WidgetTester tester) async {
    await tester.tap(find.text('Family'));
    await tester.pumpAndSettle();
  }

  bool asked(FakeBackend fake, String pathAndQuery) => fake.requests.any(
    (r) => r.method == 'GET' && '${r.url.path}${r.url.hasQuery ? '?${r.url.query}' : ''}' == pathAndQuery,
  );

  testWidgets('the chat list says Photo, not a placeholder', (tester) async {
    await home(tester, withPhoto());
    expect(find.text('Mom: 📷 beach'), findsOneWidget);
  });

  testWidgets('a photo without a caption is just a photo in the list', (tester) async {
    await home(tester, withPhoto(text: '[image]'));
    expect(find.text('Mom: 📷 Photo'), findsOneWidget);
  });

  testWidgets('a photo shows in its bubble with its caption, and opens full size on a tap', (tester) async {
    final fake = withPhoto();
    await home(tester, fake);
    await openFamily(tester);
    expect(find.text('beach'), findsOneWidget, reason: 'the caption, without the placeholder');
    expect(find.textContaining('[image]'), findsNothing);
    expect(find.byKey(const Key('media-9')), findsOneWidget);
    expect(find.descendant(of: find.byKey(const Key('media-9')), matching: find.byType(Image)), findsOneWidget);
    expect(asked(fake, '/v1/messages/9/media?thumb=1'), isTrue, reason: 'the chat loads the small picture');
    expect(asked(fake, '/v1/messages/9/media'), isFalse);

    await tester.tap(find.byKey(const Key('media-9')));
    await tester.pumpAndSettle();
    expect(find.byType(InteractiveViewer), findsOneWidget, reason: 'full screen, zoomable');
    expect(asked(fake, '/v1/messages/9/media'), isTrue, reason: 'full size');
  });

  testWidgets('a photo that cannot be loaded says so instead of showing nothing', (tester) async {
    final fake = withPhoto()
      ..media.clear()
      ..thumbs.clear();
    await home(tester, fake);
    await openFamily(tester);
    expect(find.textContaining("couldn't be loaded"), findsOneWidget);
  });

  testWidgets('the small picture is fetched once, even when the chat is drawn again', (tester) async {
    final fake = withPhoto();
    await home(tester, fake);
    await openFamily(tester);
    await tester.pageBack();
    await tester.pumpAndSettle();
    await openFamily(tester);
    expect(fake.requests.where((r) => r.url.path == '/v1/messages/9/media').length, 1);
  });
}
