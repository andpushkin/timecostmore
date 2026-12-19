import 'package:flutter_test/flutter_test.dart';
import 'package:sieve_inbox/src/models.dart';
import 'package:sieve_inbox/src/timeline.dart';

import 'fixtures.dart';

StoredMessage msg(int id, {String verdict = 'shown', String status = 'ok'}) =>
    StoredMessage.fromJson(messageJson(id, text: 'm$id', verdict: verdict)..['ai_status'] = status);

Digest digest(int id, int fromId, int toId, {int count = 0}) => Digest.fromJson({
      'id': id,
      'network': 'whatsapp',
      'chat_id': '!room:hs',
      'summary': 'sum $id',
      'urgency': 'low',
      'from_id': fromId,
      'to_id': toId,
      'count': count,
      'created_at': 1,
    });

/// A compact picture of the timeline, newest first: "5" a message, "h[4,3]" hidden ones, "s1[2,1]" a summary.
List<String> shape(List<TimelineItem> items) => [
      for (final i in items)
        switch (i) {
          MessageItem(:final message) => '${message.id}',
          HiddenRun(:final messages) => 'h[${messages.map((m) => m.id).join(',')}]',
          SummaryBlock(:final digest, :final messages) => 's${digest.id}[${messages.map((m) => m.id).join(',')}]',
        }
    ];

void main() {
  test('visible messages stand alone; hidden ones next to each other fold into one row', () {
    final newestFirst = [msg(6), msg(5, verdict: 'hidden'), msg(4, verdict: 'hidden'), msg(3), msg(2, verdict: 'hidden'), msg(1)];
    expect(shape(buildTimeline(newestFirst, const [])), ['6', 'h[5,4]', '3', 'h[2]', '1']);
  });

  test('a summary takes the place of the messages it covers; newer ones wait in the open', () {
    final newestFirst = [
      msg(7, status: 'digest'),
      msg(6, verdict: 'sent', status: 'none'),
      msg(5, status: 'digest'),
      msg(4, status: 'digest'),
      msg(3, status: 'digest'),
      msg(2, status: 'digest'),
      msg(1),
    ];
    final digests = [digest(2, 4, 5, count: 2), digest(1, 2, 3, count: 2)];
    expect(shape(buildTimeline(newestFirst, digests)), ['7', '6', 's2[5,4]', 's1[3,2]', '1']);
  });

  test('an old summary without a start covers what follows the summary before it', () {
    final newestFirst = [msg(4, status: 'digest'), msg(3, status: 'digest'), msg(2, status: 'digest'), msg(1, status: 'digest')];
    final digests = [digest(2, 0, 4), digest(1, 0, 2)];
    expect(shape(buildTimeline(newestFirst, digests)), ['s2[4,3]', 's1[2,1]']);
  });

  test('nothing loaded yet for a summary: it does not show', () {
    expect(shape(buildTimeline([msg(9)], [digest(1, 2, 3)])), ['9']);
  });

  test('each item has a steady key for remembering it was opened', () {
    final items = buildTimeline([msg(3, verdict: 'hidden'), msg(2, status: 'digest')], [digest(7, 2, 2)]);
    expect(items.map((i) => i.key), ['hidden-3', 'summary-7']);
  });
}
