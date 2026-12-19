/// What a chat shows, top to bottom: messages, runs of hidden ones folded into one row, and AI summaries
/// standing in for the messages they cover. Every message stays one tap away.
library;

import 'models.dart';

sealed class TimelineItem {
  const TimelineItem();

  /// Steady across reloads and new messages, so an opened row stays open.
  String get key;

  /// Newest first.
  List<StoredMessage> get messages;
}

class MessageItem extends TimelineItem {
  const MessageItem(this.message);

  final StoredMessage message;

  @override
  String get key => 'message-${message.id}';

  @override
  List<StoredMessage> get messages => [message];
}

/// Messages next to each other that the AI (or a rule) hid.
class HiddenRun extends TimelineItem {
  const HiddenRun(this.messages);

  @override
  final List<StoredMessage> messages;

  @override
  String get key => 'hidden-${messages.last.id}';
}

/// A summary of a group chat and the loaded messages it covers.
class SummaryBlock extends TimelineItem {
  const SummaryBlock(this.digest, this.messages);

  final Digest digest;

  @override
  final List<StoredMessage> messages;

  @override
  String get key => 'summary-${digest.id}';
}

/// Builds a chat's timeline from its messages (newest first) and its summaries (any order); newest first.
List<TimelineItem> buildTimeline(List<StoredMessage> newestFirst, List<Digest> digests) {
  // Each summary covers the messages waiting for it: from its first message (or, for summaries stored
  // before that was kept, from just after the previous summary) up to its last.
  final ranges = <(int, int, Digest)>[];
  var previousTo = 0;
  for (final d in [...digests]..sort((a, b) => a.toId.compareTo(b.toId))) {
    ranges.add((d.fromId > 0 ? d.fromId : previousTo + 1, d.toId, d));
    previousTo = d.toId;
  }
  Digest? coveredBy(StoredMessage m) {
    if (!m.awaitsSummary) return null;
    for (final (from, to, d) in ranges) {
      if (m.id >= from && m.id <= to) return d;
    }
    return null;
  }

  final out = <TimelineItem>[];
  final blocks = <int, List<StoredMessage>>{};
  for (final m in newestFirst) {
    final d = coveredBy(m);
    if (d != null) {
      final covered = blocks[d.id];
      if (covered == null) {
        blocks[d.id] = [m];
        out.add(SummaryBlock(d, blocks[d.id]!));
      } else {
        covered.add(m);
      }
    } else if (m.isHidden && out.isNotEmpty && out.last is HiddenRun) {
      (out.last as HiddenRun).messages.add(m);
    } else if (m.isHidden) {
      out.add(HiddenRun([m]));
    } else {
      out.add(MessageItem(m));
    }
  }
  return out;
}
