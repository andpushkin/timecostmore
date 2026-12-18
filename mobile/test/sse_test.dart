import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/sse.dart';

Stream<List<int>> chunks(List<String> parts) => Stream.fromIterable(parts.map(utf8.encode));

void main() {
  test('parses events split across chunks', () async {
    final events = await parseSse(chunks(['event: mess', 'age\ndata: {"a"', ':1}\n', '\n'])).toList();
    expect(events, hasLength(1));
    expect(events.single.event, 'message');
    expect(events.single.data, '{"a":1}');
  });

  test('multi-line data joined with newline, comments ignored, default event name', () async {
    final events = await parseSse(chunks([': ping\n\ndata: one\ndata: two\n\n'])).toList();
    expect(events.single.event, 'message');
    expect(events.single.data, 'one\ntwo');
  });

  test('handles CRLF and multibyte characters split across chunks', () async {
    final bytes = utf8.encode('event: message\r\ndata: привет\r\n\r\n');
    final events = await parseSse(Stream.fromIterable([bytes.sublist(0, 25), bytes.sublist(25)])).toList();
    expect(events.single.data, 'привет');
  });

  test('incomplete trailing event is not emitted', () async {
    final events = await parseSse(chunks(['data: partial'])).toList();
    expect(events, isEmpty);
  });
}
