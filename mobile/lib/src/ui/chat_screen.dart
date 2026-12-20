import 'dart:async';

import 'package:flutter/material.dart';

import '../controller.dart';
import '../models.dart';
import '../timeline.dart';
import '../platform.dart' as platform;
import 'palette.dart';

String _two(int n) => n.toString().padLeft(2, '0');

String _clock(DateTime t) => '${_two(t.hour)}:${_two(t.minute)}';

/// A network's name as it writes it: "WhatsApp", "Telegram".
String networkName(String network) => switch (network) {
  'whatsapp' => 'WhatsApp',
  'telegram' => 'Telegram',
  '' => '',
  _ => network[0].toUpperCase() + network.substring(1),
};

/// A network's own colour (darkened enough to read as text on white).
Color networkColor(String network) => switch (network) {
  'whatsapp' => const Color(0xFF1DAA61),
  'telegram' => const Color(0xFF2AABEE),
  _ => const Color(0xFF8696A0),
};

IconData networkIcon(String network) => switch (network) {
  'whatsapp' => Icons.call,
  'telegram' => Icons.telegram,
  _ => Icons.forum,
};

/// Where a chat or contact comes from: the network's mark and name, in its colour.
class NetworkTag extends StatelessWidget {
  const NetworkTag(this.network, {super.key, this.size = 12});

  final String network;
  final double size;

  @override
  Widget build(BuildContext context) {
    final color = networkColor(network);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(networkIcon(network), size: size + 2, color: color),
        const SizedBox(width: 3),
        Text(
          networkName(network),
          style: TextStyle(fontSize: size, color: color, fontWeight: FontWeight.w500),
        ),
      ],
    );
  }
}

/// Two messages written by the same person (me counts as one person).
bool _sameAuthor(StoredMessage a, StoredMessage b) =>
    a.isOutgoing == b.isOutgoing && (a.isOutgoing || a.senderId == b.senderId);

bool _sameDay(DateTime a, DateTime b) => a.year == b.year && a.month == b.month && a.day == b.day;

/// "14:05" today, "Yesterday", or "03.12" for older days (chat list).
String shortTime(DateTime t) {
  final now = DateTime.now();
  if (_sameDay(t, now)) return _clock(t);
  if (_sameDay(t, now.subtract(const Duration(days: 1)))) return 'Yesterday';
  return '${_two(t.day)}.${_two(t.month)}';
}

/// "Today", "Yesterday", or "3 December 2026" (day separators in a chat).
String _dayLabel(DateTime t) {
  const months = [
    'January',
    'February',
    'March',
    'April',
    'May',
    'June',
    'July',
    'August',
    'September',
    'October',
    'November',
    'December',
  ];
  final now = DateTime.now();
  if (_sameDay(t, now)) return 'Today';
  if (_sameDay(t, now.subtract(const Duration(days: 1)))) return 'Yesterday';
  return '${t.day} ${months[t.month - 1]}${t.year == now.year ? '' : ' ${t.year}'}';
}

/// A steady colour per name, so each person in a group keeps theirs.
Color _tint(String key, Brightness b) {
  const hues = [12.0, 35.0, 95.0, 150.0, 190.0, 215.0, 265.0, 300.0, 335.0];
  final hue = hues[key.codeUnits.fold(0, (a, c) => (a * 31 + c) & 0x7fffffff) % hues.length];
  return HSLColor.fromAHSL(1, hue, 0.55, b == Brightness.dark ? 0.7 : 0.4).toColor();
}

String _initials(String label) {
  final words = label
      .trim()
      .split(RegExp(r'\s+'))
      .where((w) => w.isNotEmpty && RegExp(r'[\p{L}\p{N}]', unicode: true).hasMatch(w[0]));
  final letters = words.take(2).map((w) => w.characters.first.toUpperCase()).join();
  return letters.isEmpty ? '#' : letters;
}

/// Round avatar with the chat's initials and a small network mark.
class ChatAvatar extends StatelessWidget {
  const ChatAvatar({super.key, required this.label, required this.network, this.radius = 24});

  final String label;
  final String network;
  final double radius;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SizedBox.square(
      dimension: radius * 2,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          CircleAvatar(
            radius: radius,
            backgroundColor: _tint(label, theme.brightness).withValues(alpha: 0.85),
            child: Text(
              _initials(label),
              style: TextStyle(color: Colors.white, fontSize: radius * 0.7, fontWeight: FontWeight.w600),
            ),
          ),
          Positioned(
            right: -2,
            bottom: -2,
            child: Container(
              padding: const EdgeInsets.all(3),
              decoration: BoxDecoration(color: theme.colorScheme.surface, shape: BoxShape.circle),
              child: CircleAvatar(
                radius: radius * 0.32,
                backgroundColor: networkColor(network),
                child: Icon(networkIcon(network), color: Colors.white, size: radius * 0.4),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// One row of the chat list: avatar, name, latest message, time and unread count.
class ConversationTile extends StatelessWidget {
  const ConversationTile({super.key, required this.conversation, required this.onTap, this.selected = false});

  final Conversation conversation;
  final VoidCallback onTap;

  /// Open beside the list.
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final c = conversation;
    final theme = Theme.of(context);
    final p = Palette.of(context);
    final unread = c.unread > 0;
    final summarized = c.digest != null && c.digest!.toId >= c.last.id;
    return Material(
      color: selected ? p.selected : p.list,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.only(left: 12),
          child: Row(
            children: [
              ChatAvatar(label: c.label, network: c.network, radius: 25),
              const SizedBox(width: 13),
              Expanded(
                child: Container(
                  padding: const EdgeInsets.fromLTRB(0, 12, 14, 12),
                  decoration: BoxDecoration(
                    border: Border(bottom: BorderSide(color: p.divider)),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              c.label,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 16.5,
                                color: p.text,
                                fontWeight: unread ? FontWeight.w600 : FontWeight.w500,
                              ),
                            ),
                          ),
                          const SizedBox(width: 6),
                          NetworkTag(c.network, size: 11),
                          const SizedBox(width: 8),
                          Text(
                            shortTime(c.last.sentTime),
                            style: TextStyle(
                              fontSize: 12,
                              color: unread ? p.badge : p.muted,
                              fontWeight: unread ? FontWeight.w600 : null,
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 3),
                      Row(
                        children: [
                          if (summarized) ...[
                            Icon(Icons.summarize_outlined, size: 16, color: _urgencyColor(theme, c.digest!.urgency)),
                            const SizedBox(width: 4),
                          ] else if (c.last.isHidden) ...[
                            Icon(Icons.filter_alt_outlined, size: 16, color: p.muted),
                            const SizedBox(width: 4),
                          ],
                          Expanded(
                            child: Text(
                              summarized ? c.digest!.summary : c.preview,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 14,
                                color: p.muted,
                                fontStyle: c.last.isHidden && !summarized ? FontStyle.italic : null,
                              ),
                            ),
                          ),
                          if (unread)
                            Container(
                              margin: const EdgeInsets.only(left: 6),
                              constraints: const BoxConstraints(minWidth: 20),
                              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                              decoration: BoxDecoration(color: p.badge, borderRadius: BorderRadius.circular(10)),
                              child: Text(
                                '${c.unread}',
                                textAlign: TextAlign.center,
                                style: TextStyle(
                                  fontSize: 12,
                                  fontWeight: FontWeight.w600,
                                  color: theme.brightness == Brightness.dark ? p.list : Colors.white,
                                ),
                              ),
                            )
                          else if (c.hidden > 0)
                            Tooltip(
                              message: '${c.hidden} hidden by the AI filter',
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const SizedBox(width: 6),
                                  Icon(Icons.filter_alt_outlined, size: 14, color: p.muted),
                                  Text('${c.hidden}', style: TextStyle(fontSize: 12, color: p.muted)),
                                ],
                              ),
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

Color _urgencyColor(ThemeData theme, Urgency u) => switch (u) {
  Urgency.high => theme.colorScheme.error,
  Urgency.medium => theme.colorScheme.tertiary,
  Urgency.low => theme.colorScheme.outline,
};

String _ago(DateTime t) {
  final d = DateTime.now().difference(t);
  if (d.inMinutes < 1) return 'just now';
  if (d.inHours < 1) return '${d.inMinutes} min ago';
  if (d.inDays < 1) return '${d.inHours} h ago';
  return shortTime(t);
}

/// An AI summary standing in for the messages it covers; a tap shows (or folds) them.
class SummaryRow extends StatelessWidget {
  const SummaryRow({super.key, required this.digest, required this.loaded, required this.open, required this.onTap});

  final Digest digest;

  /// How many of its messages are loaded (it may cover older ones not loaded yet).
  final int loaded;
  final bool open;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final color = _urgencyColor(theme, digest.urgency);
    final urgency = switch (digest.urgency) {
      Urgency.high => 'Urgent',
      Urgency.medium => 'Worth a look',
      Urgency.low => 'Nothing urgent',
    };
    final n = digest.count > 0 ? digest.count : loaded;
    final p = Palette.of(context);
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560),
        child: Card(
          margin: const EdgeInsets.symmetric(vertical: 6),
          color: p.incoming,
          elevation: 0.5,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(8),
            side: BorderSide(color: color.withValues(alpha: 0.5)),
          ),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 10, 12, 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(Icons.summarize_outlined, size: 18, color: color),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Text('AI summary · ${_ago(digest.createdTime)}', style: theme.textTheme.labelMedium),
                      ),
                      Text(
                        urgency,
                        style: theme.textTheme.labelMedium?.copyWith(color: color, fontWeight: FontWeight.w600),
                      ),
                    ],
                  ),
                  const SizedBox(height: 6),
                  Text(digest.summary),
                  Align(
                    alignment: Alignment.centerRight,
                    child: Text(
                      open ? 'Hide messages' : 'Show ${n == 1 ? 'the message' : 'all $n messages'}',
                      style: theme.textTheme.labelMedium?.copyWith(color: p.accent),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A row standing in for messages next to each other that the AI hid; a tap shows (or folds) them.
class HiddenRow extends StatelessWidget {
  const HiddenRow({super.key, required this.messages, required this.open, required this.onTap});

  /// Newest first.
  final List<StoredMessage> messages;
  final bool open;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = Palette.of(context);
    final n = messages.length;
    final reasons = {
      for (final m in messages)
        if ((m.aiReason ?? '').isNotEmpty) m.aiReason!,
    }.take(2).join('; ');
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Material(
          color: p.notice,
          borderRadius: BorderRadius.circular(8),
          elevation: 0.5,
          child: InkWell(
            borderRadius: BorderRadius.circular(8),
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(open ? Icons.expand_less : Icons.filter_alt_outlined, size: 16, color: p.noticeText),
                  const SizedBox(width: 6),
                  if (open)
                    Text('Hide again', style: TextStyle(color: p.noticeText, fontSize: 12.5))
                  else ...[
                    Flexible(
                      child: Text(
                        '$n ${n == 1 ? 'message' : 'messages'} hidden by AI${reasons.isEmpty ? '' : ' · $reasons'}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: p.noticeText, fontSize: 12.5),
                      ),
                    ),
                    Text(' · ', style: TextStyle(color: p.noticeText, fontSize: 12.5)),
                    Text(
                      'Show',
                      style: TextStyle(color: p.accent, fontSize: 12.5, fontWeight: FontWeight.w600),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// How the AI treats one chat and when it notifies; read-only in a view.
class ChatSettingsSheet extends StatelessWidget {
  const ChatSettingsSheet({super.key, required this.controller, required this.conversation});

  final InboxController controller;
  final Conversation conversation;

  static Key digestKey(int hours) => Key('digest-$hours');
  static Key notifyKey(NotifyLevel n) => Key('notify-${n.name}');

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final t = controller.thread;
        final c =
            t != null && t.conversation.network == conversation.network && t.conversation.chatId == conversation.chatId
            ? t.conversation
            : conversation;
        final locked = controller.readOnly;
        Widget option(Key key, String title, String? subtitle, bool selected, VoidCallback onTap) => ListTile(
          key: key,
          dense: true,
          enabled: !locked,
          title: Text(title),
          subtitle: subtitle == null ? null : Text(subtitle),
          trailing: selected ? Icon(Icons.check, color: theme.colorScheme.primary) : null,
          selected: selected,
          onTap: selected ? null : onTap,
        );
        Widget heading(String s) => Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
          child: Text(s, style: theme.textTheme.titleSmall?.copyWith(color: theme.colorScheme.primary)),
        );
        return SafeArea(
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                  child: Text(
                    c.label,
                    style: theme.textTheme.titleMedium,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (locked)
                  const Padding(
                    padding: EdgeInsets.fromLTRB(16, 4, 16, 0),
                    child: Text('Read-only view: settings can’t be changed'),
                  ),
                heading('AI check'),
                for (final h in digestHourChoices)
                  option(
                    digestKey(h),
                    h == 0
                        ? 'Check each message'
                        : h == 1
                        ? 'Summary every hour'
                        : 'Summary after an hour of quiet, or within $h hours',
                    h == 0
                        ? 'The AI looks at every message as it arrives'
                        : h == digestHourChoices.last
                        ? 'Messages show at once; the AI sums them up (fewer AI calls)'
                        : null,
                    c.digestHours == h,
                    () => controller.setChatSettings(c, digestHours: h),
                  ),
                heading('Notify'),
                for (final n in NotifyLevel.values)
                  option(notifyKey(n), n.label, null, c.notify == n, () => controller.setChatSettings(c, notify: n)),
                if (c.digestHours > 0)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
                    child: Text(
                      'Messages waiting for a summary never notify on their own; the summary does, if urgent enough. '
                      'While you don’t open the chat, each summary waits longer: 8 h, 16 h, 24 h, 2 days, then a week.',
                      style: theme.textTheme.bodySmall,
                    ),
                  ),
                const SizedBox(height: 8),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// One message in a chat: mine on the right in green, others on the left in white (with their name in groups),
/// the time inside the bubble. The first of a run from one person gets the tail (and the name).
class MessageBubble extends StatelessWidget {
  const MessageBubble({
    super.key,
    required this.message,
    required this.showSender,
    this.tail = true,
    this.onAlwaysShow,
    this.loadMedia,
    this.onOpenMedia,
  });

  static const alwaysShowKey = Key('always-show');

  /// The attachment of message [id] (a photo, a video's frame, a file's row).
  static Key mediaKey(int id) => Key('media-$id');

  final StoredMessage message;

  /// A group: name who wrote it (on the first of their run).
  final bool showSender;

  /// The first of a run of messages from one person.
  final bool tail;

  /// A hidden message: let this sender through from now on.
  final VoidCallback? onAlwaysShow;

  /// Loads the message's attachment (the small picture with `thumb`); without it, attachments aren't shown.
  final Future<MediaBytes> Function(StoredMessage m, {bool thumb})? loadMedia;

  /// A tap on the attachment: the photo full screen, the video or file opened.
  final VoidCallback? onOpenMedia;

  @override
  Widget build(BuildContext context) {
    final m = message;
    final kind = loadMedia == null ? null : m.media;
    final text = kind == null ? m.text : m.caption;
    final theme = Theme.of(context);
    final p = Palette.of(context);
    final mine = m.isOutgoing;
    final color = mine ? p.outgoing : p.incoming;
    final small = TextStyle(fontSize: 11, color: p.muted);
    final body = TextStyle(fontSize: 14.5, height: 1.3, color: p.text);
    const r = Radius.circular(8);
    final bubble = Material(
      color: color,
      elevation: 0.6,
      shadowColor: Colors.black38,
      borderRadius: BorderRadius.only(
        topLeft: !mine && tail ? Radius.zero : r,
        topRight: mine && tail ? Radius.zero : r,
        bottomLeft: r,
        bottomRight: r,
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(9, 6, 8, 5),
        // As wide as the text needs (up to the limit), not the whole row.
        child: IntrinsicWidth(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              if (showSender && tail && !mine)
                Padding(
                  padding: const EdgeInsets.only(bottom: 2),
                  child: Text(
                    m.senderLabel,
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                      color: _tint(m.senderLabel, theme.brightness),
                    ),
                  ),
                ),
              if (kind != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 4),
                  child: _Attachment(
                    key: mediaKey(m.id),
                    message: m,
                    kind: kind,
                    load: loadMedia!,
                    onOpen: onOpenMedia,
                  ),
                ),
              // The time sits at the end of the text's last line when there is room, else on a line of its own on
              // the right: an invisible copy of the text, ended by a blank as wide as the time, sizes the bubble.
              Stack(
                children: [
                  ExcludeSemantics(
                    child: Text.rich(
                      TextSpan(
                        text: text,
                        children: const [WidgetSpan(child: SizedBox(width: 44, height: 12))],
                      ),
                      style: body.copyWith(color: Colors.transparent),
                    ),
                  ),
                  Positioned.fill(child: Text(text, style: body)),
                  Positioned(right: 0, bottom: 0, child: Text(_clock(m.sentTime), style: small)),
                ],
              ),
              if (m.isHidden && (m.aiReason ?? '').isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text('Hidden by AI: ${m.aiReason}', style: small.copyWith(fontStyle: FontStyle.italic)),
                ),
              if (m.aiUnavailable)
                Text('AI filter unavailable, not checked', style: small.copyWith(color: theme.colorScheme.error)),
              if (onAlwaysShow != null)
                Align(
                  alignment: Alignment.centerRight,
                  child: TextButton(
                    key: alwaysShowKey,
                    style: TextButton.styleFrom(foregroundColor: p.accent, visualDensity: VisualDensity.compact),
                    onPressed: onAlwaysShow,
                    child: const Text('Always show this sender'),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
    return Padding(
      padding: EdgeInsets.only(top: tail ? 6 : 2, left: mine ? 56 : 8, right: mine ? 8 : 56),
      child: Align(
        alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 560),
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              bubble,
              if (tail)
                Positioned(
                  top: 0,
                  left: mine ? null : -8,
                  right: mine ? -8 : null,
                  child: CustomPaint(size: const Size(8, 13), painter: _Tail(color, mine)),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A photo or video (its small picture) inside a bubble, or a row for a voice message or file; a tap opens it.
class _Attachment extends StatefulWidget {
  const _Attachment({super.key, required this.message, required this.kind, required this.load, this.onOpen});

  final StoredMessage message;
  final MediaKind kind;
  final Future<MediaBytes> Function(StoredMessage m, {bool thumb}) load;
  final VoidCallback? onOpen;

  @override
  State<_Attachment> createState() => _AttachmentState();
}

class _AttachmentState extends State<_Attachment> {
  Future<MediaBytes>? _small;

  bool get _picture => widget.kind == MediaKind.image || widget.kind == MediaKind.video;

  @override
  void initState() {
    super.initState();
    if (_picture) _small = widget.load(widget.message, thumb: true);
  }

  @override
  Widget build(BuildContext context) {
    final p = Palette.of(context);
    final kind = widget.kind;
    if (!_picture) {
      return Material(
        color: p.muted.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(6),
        child: InkWell(
          borderRadius: BorderRadius.circular(6),
          onTap: widget.onOpen,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(kind == MediaKind.audio ? Icons.mic : Icons.insert_drive_file, color: p.accent),
                const SizedBox(width: 8),
                Flexible(
                  child: Text(
                    kind.label,
                    style: TextStyle(color: p.text, fontWeight: FontWeight.w500),
                  ),
                ),
                const SizedBox(width: 12),
                Icon(Icons.download, size: 20, color: p.muted),
              ],
            ),
          ),
        ),
      );
    }
    Widget box(Widget child) => SizedBox(
      width: 240,
      height: 160,
      child: ColoredBox(
        color: p.muted.withValues(alpha: 0.15),
        child: Center(child: child),
      ),
    );
    Widget failed() => box(
      Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.broken_image_outlined, color: p.muted),
            const SizedBox(height: 6),
            Text(
              "${kind.label} couldn't be loaded",
              textAlign: TextAlign.center,
              style: TextStyle(color: p.muted, fontSize: 12.5),
            ),
          ],
        ),
      ),
    );
    return GestureDetector(
      onTap: widget.onOpen,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(6),
        child: FutureBuilder<MediaBytes>(
          future: _small,
          builder: (context, snap) {
            if (snap.hasError) return failed();
            if (!snap.hasData) {
              return box(const SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2)));
            }
            return Stack(
              alignment: Alignment.center,
              children: [
                ConstrainedBox(
                  constraints: const BoxConstraints(minWidth: 120, maxWidth: 320, maxHeight: 340),
                  child: Image.memory(
                    snap.data!.bytes,
                    fit: BoxFit.cover,
                    gaplessPlayback: true,
                    // Until the picture is decoded it has no size: keep the loading box meanwhile.
                    frameBuilder: (_, child, frame, sync) =>
                        sync || frame != null ? child : box(Icon(Icons.image_outlined, color: p.muted)),
                    errorBuilder: (_, _, _) => failed(),
                  ),
                ),
                if (kind == MediaKind.video)
                  const CircleAvatar(
                    radius: 24,
                    backgroundColor: Colors.black54,
                    child: Icon(Icons.play_arrow, color: Colors.white, size: 32),
                  ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// A photo full screen, zoomable.
class PhotoViewer extends StatelessWidget {
  const PhotoViewer({super.key, required this.photo});

  final Future<MediaBytes> photo;

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: Colors.black,
    appBar: AppBar(backgroundColor: Colors.black, foregroundColor: Colors.white),
    body: FutureBuilder<MediaBytes>(
      future: photo,
      builder: (context, snap) {
        if (snap.hasError) {
          return const Center(
            child: Text("The photo couldn't be loaded", style: TextStyle(color: Colors.white70)),
          );
        }
        if (!snap.hasData) return const Center(child: CircularProgressIndicator());
        return InteractiveViewer(maxScale: 6, child: Center(child: Image.memory(snap.data!.bytes)));
      },
    ),
  );
}

/// The little corner a bubble points with, on the side of whoever wrote it.
class _Tail extends CustomPainter {
  const _Tail(this.color, this.mine);

  final Color color;
  final bool mine;

  @override
  void paint(Canvas canvas, Size size) {
    final path = mine
        ? (Path()
            ..moveTo(0, 0)
            ..lineTo(size.width, 0)
            ..lineTo(0, size.height)
            ..close())
        : (Path()
            ..moveTo(size.width, 0)
            ..lineTo(0, 0)
            ..lineTo(size.width, size.height)
            ..close());
    canvas.drawPath(path, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_Tail old) => old.color != color || old.mine != mine;
}

/// A day's first message gets a chip with the date, like messengers do.
class _DayChip extends StatelessWidget {
  const _DayChip(this.day);

  final DateTime day;

  @override
  Widget build(BuildContext context) {
    final p = Palette.of(context);
    final dark = Theme.of(context).brightness == Brightness.dark;
    return Center(
      child: Container(
        margin: const EdgeInsets.symmetric(vertical: 10),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 5),
        decoration: BoxDecoration(
          color: dark ? p.notice : p.incoming,
          borderRadius: BorderRadius.circular(8),
          boxShadow: const [BoxShadow(color: Color(0x1A000000), blurRadius: 1, offset: Offset(0, 1))],
        ),
        child: Text(_dayLabel(day), style: TextStyle(fontSize: 12.5, color: p.muted)),
      ),
    );
  }
}

/// A conversation: all its messages as bubbles, oldest at the top, and a box to answer at the bottom. Messages
/// the AI hid fold into one row, and a summary stands in for the messages it covers; a tap opens either.
class ChatScreen extends StatefulWidget {
  const ChatScreen({super.key, required this.controller, required this.conversation, this.embedded = false});

  static const composerKey = Key('chat-composer');
  static const settingsKey = Key('chat-settings');
  static const sendKey = Key('chat-send');

  /// The row standing in for a timeline item (hidden messages or a summary).
  static Key foldKey(TimelineItem item) => Key('fold-${item.key}');

  final InboxController controller;
  final Conversation conversation;

  /// Shown beside the chat list (wide screens) rather than as a screen of its own: no back arrow.
  final bool embedded;

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final _text = TextEditingController();
  bool _sending = false;
  ChatThread? _mine;

  /// Rows (hidden messages, summaries) opened to show their messages.
  final _open = <String>{};

  void _toggle(TimelineItem item) =>
      setState(() => _open.contains(item.key) ? _open.remove(item.key) : _open.add(item.key));

  @override
  void initState() {
    super.initState();
    // After this frame: opening notifies listeners, which must not happen while the route is being built.
    scheduleMicrotask(() async {
      if (!mounted) return;
      final open = widget.controller.openChat(widget.conversation);
      _mine = widget.controller.thread;
      await open;
    });
  }

  @override
  void dispose() {
    _text.dispose();
    final c = widget.controller;
    final mine = _mine;
    scheduleMicrotask(() {
      if (mine != null && identical(c.thread, mine)) c.closeChat();
    });
    super.dispose();
  }

  Future<void> _send() async {
    final text = _text.text.trim();
    if (text.isEmpty || _sending) return;
    setState(() => _sending = true);
    final error = await widget.controller.sendInChat(text);
    if (!mounted) return;
    setState(() {
      _sending = false;
      if (error == null) _text.clear();
    });
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final theme = Theme.of(context);
    final conv = widget.conversation;
    return ListenableBuilder(
      listenable: c,
      builder: (context, _) {
        final open = c.thread;
        final t = open != null && open.conversation.network == conv.network && open.conversation.chatId == conv.chatId
            ? open
            : null;
        final messages = t?.messages ?? const <StoredMessage>[];
        final label = t?.conversation.label ?? conv.label;
        final current = t?.conversation ?? conv;
        final group = (current.group ?? false) || messages.any((m) => !m.isOutgoing && m.senderLabel != label);
        final items = buildTimeline(messages, t?.digests ?? const []);
        final extra = t != null && (t.hasOlder || t.loadingOlder) ? 1 : 0;
        final p = Palette.of(context);
        return Scaffold(
          backgroundColor: p.wallpaper,
          appBar: AppBar(
            automaticallyImplyLeading: !widget.embedded,
            titleSpacing: widget.embedded ? 16 : 0,
            title: Row(
              children: [
                ChatAvatar(label: label, network: conv.network, radius: 20),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w500),
                      ),
                      Row(
                        children: [
                          NetworkTag(conv.network, size: 12),
                          if (current.digestHours > 0)
                            Flexible(
                              child: Text(
                                current.digestHours == 1
                                    ? ' · AI summary every hour'
                                    : ' · AI summary after 1 h of quiet, within ${current.digestHours} h',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant),
                              ),
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
            actions: [
              IconButton(
                key: ChatScreen.settingsKey,
                tooltip: 'Chat settings',
                icon: const Icon(Icons.tune),
                onPressed: () => showModalBottomSheet<void>(
                  context: context,
                  isScrollControlled: true,
                  showDragHandle: true,
                  builder: (_) => ChatSettingsSheet(controller: c, conversation: current),
                ),
              ),
            ],
          ),
          body: Column(
            children: [
              Expanded(
                child: t == null || (t.loading && messages.isEmpty)
                    ? const Center(child: CircularProgressIndicator())
                    : messages.isEmpty
                    ? Center(
                        child: Text('No messages here', style: TextStyle(color: p.muted)),
                      )
                    : ListView.builder(
                        reverse: true,
                        padding: EdgeInsets.symmetric(horizontal: widget.embedded ? 48 : 6, vertical: 8),
                        itemCount: items.length + extra,
                        itemBuilder: (context, i) {
                          if (i == items.length) {
                            return Center(
                              child: t.loadingOlder
                                  ? const Padding(
                                      padding: EdgeInsets.all(12),
                                      child: SizedBox.square(
                                        dimension: 24,
                                        child: CircularProgressIndicator(strokeWidth: 2),
                                      ),
                                    )
                                  : TextButton(onPressed: c.loadOlderInChat, child: const Text('Load older')),
                            );
                          }
                          final item = items[i];
                          final olderItem = i + 1 < items.length ? items[i + 1] : null;
                          final older = olderItem?.messages.first;
                          final first = item.messages.last;
                          final sameDay = older != null && _sameDay(older.sentTime, first.sentTime);
                          // A message right after another from the same person, same day: no tail, no name again.
                          final tail =
                              !(sameDay &&
                                  olderItem is MessageItem &&
                                  item is MessageItem &&
                                  _sameAuthor(older, first));
                          final body = _item(c, item, group, tail);
                          if (sameDay) return body;
                          return Column(children: [_DayChip(first.sentTime), body]);
                        },
                      ),
              ),
              if (t != null) _footer(context, t),
            ],
          ),
        );
      },
    );
  }

  /// One timeline item: a message, or a folded row that opens to show its messages (oldest first).
  Widget _item(InboxController c, TimelineItem item, bool group, bool tail) {
    Widget bubble(StoredMessage m, {bool tail = true}) => MessageBubble(
      message: m,
      showSender: group,
      tail: tail,
      loadMedia: c.media,
      onOpenMedia: () => _openMedia(m),
      onAlwaysShow: m.isHidden && !c.readOnly ? () => c.alwaysShow(m) : null,
    );
    final open = _open.contains(item.key);
    final row = switch (item) {
      MessageItem() => null,
      HiddenRun(:final messages) => HiddenRow(
        key: ChatScreen.foldKey(item),
        messages: messages,
        open: open,
        onTap: () => _toggle(item),
      ),
      SummaryBlock(:final digest, :final messages) => SummaryRow(
        key: ChatScreen.foldKey(item),
        digest: digest,
        loaded: messages.length,
        open: open,
        onTap: () => _toggle(item),
      ),
    };
    if (row == null) return bubble(item.messages.single, tail: tail);
    if (!open) return row;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [row, for (final m in item.messages.reversed) bubble(m)],
    );
  }

  /// A photo opens full screen in the app; a video, voice message or file in the browser.
  Future<void> _openMedia(StoredMessage m) async {
    final c = widget.controller;
    if (m.media == MediaKind.image) {
      await Navigator.push(
        context,
        MaterialPageRoute<void>(fullscreenDialog: true, builder: (_) => PhotoViewer(photo: c.media(m))),
      );
      return;
    }
    final messenger = ScaffoldMessenger.of(context);
    try {
      final file = await c.media(m);
      final ext = file.type.split('/').last.split(';').first;
      if (!await platform.openMedia(file, 'sieve-${m.id}.$ext')) {
        messenger.showSnackBar(const SnackBar(content: Text('Open the web app to play videos and open files')));
      }
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text("${m.media!.label} couldn't be loaded")));
    }
  }

  Widget _footer(BuildContext context, ChatThread t) {
    final c = widget.controller;
    final theme = Theme.of(context);
    final p = Palette.of(context);
    Widget note(String s) => Container(
      color: p.panel,
      padding: const EdgeInsets.all(14),
      child: SafeArea(
        top: false,
        child: Text(
          s,
          textAlign: TextAlign.center,
          style: theme.textTheme.bodySmall?.copyWith(color: p.muted),
        ),
      ),
    );
    if (c.readOnly) return note('Read-only view: replies are off');
    if (!t.canReply) return note('This chat came in through the forwarder, so it cannot be answered from here');
    return Container(
      color: p.panel,
      child: SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(10, 8, 10, 8),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (t.replyError != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 4),
                  child: Text(t.replyError!, style: TextStyle(color: theme.colorScheme.error)),
                ),
              Row(
                crossAxisAlignment: CrossAxisAlignment.end,
                children: [
                  Expanded(
                    child: TextField(
                      key: ChatScreen.composerKey,
                      controller: _text,
                      minLines: 1,
                      maxLines: 5,
                      maxLength: 4000,
                      textCapitalization: TextCapitalization.sentences,
                      decoration: InputDecoration(
                        hintText: 'Type a message',
                        counterText: '',
                        filled: true,
                        fillColor: theme.brightness == Brightness.dark ? p.selected : Colors.white,
                        isDense: true,
                        border: OutlineInputBorder(
                          borderRadius: BorderRadius.circular(24),
                          borderSide: BorderSide.none,
                        ),
                        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  IconButton.filled(
                    key: ChatScreen.sendKey,
                    style: IconButton.styleFrom(backgroundColor: p.accent, foregroundColor: Colors.white),
                    tooltip: 'Send',
                    onPressed: _sending ? null : _send,
                    icon: _sending
                        ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                        : const Icon(Icons.send),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
