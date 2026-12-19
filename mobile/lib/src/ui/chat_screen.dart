import 'dart:async';

import 'package:flutter/material.dart';

import '../controller.dart';
import '../models.dart';
import '../timeline.dart';

String _two(int n) => n.toString().padLeft(2, '0');

String _clock(DateTime t) => '${_two(t.hour)}:${_two(t.minute)}';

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
  const months = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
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
  final words = label.trim().split(RegExp(r'\s+')).where((w) => w.isNotEmpty && RegExp(r'[\p{L}\p{N}]', unicode: true).hasMatch(w[0]));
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
    final mark = switch (network) { 'whatsapp' => 'W', 'telegram' => 'T', '' => '?', _ => network[0].toUpperCase() };
    return SizedBox.square(
      dimension: radius * 2,
      child: Stack(clipBehavior: Clip.none, children: [
        CircleAvatar(
          radius: radius,
          backgroundColor: _tint(label, theme.brightness).withValues(alpha: 0.85),
          child: Text(_initials(label), style: TextStyle(color: Colors.white, fontSize: radius * 0.7, fontWeight: FontWeight.w600)),
        ),
        Positioned(
          right: -2,
          bottom: -2,
          child: Container(
            padding: const EdgeInsets.all(3),
            decoration: BoxDecoration(color: theme.colorScheme.surface, shape: BoxShape.circle),
            child: CircleAvatar(
              radius: radius * 0.3,
              backgroundColor: network == 'telegram' ? const Color(0xFF2AABEE) : const Color(0xFF25A35A),
              child: Text(mark, style: TextStyle(color: Colors.white, fontSize: radius * 0.3, fontWeight: FontWeight.bold)),
            ),
          ),
        ),
      ]),
    );
  }
}

/// One row of the chat list: avatar, name, latest message, time and unread count.
class ConversationTile extends StatelessWidget {
  const ConversationTile({super.key, required this.conversation, required this.onTap});

  final Conversation conversation;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = conversation;
    final theme = Theme.of(context);
    final unread = c.unread > 0;
    final summarized = c.digest != null && c.digest!.toId >= c.last.id;
    return ListTile(
      onTap: onTap,
      leading: ChatAvatar(label: c.label, network: c.network),
      title: Text(c.label,
          maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(fontWeight: unread ? FontWeight.bold : FontWeight.w500)),
      subtitle: Row(children: [
        if (summarized) ...[
          Icon(Icons.summarize_outlined, size: 16, color: _urgencyColor(theme, c.digest!.urgency)),
          const SizedBox(width: 4),
        ] else if (c.last.isHidden) ...[
          Icon(Icons.filter_alt_outlined, size: 16, color: theme.colorScheme.outline),
          const SizedBox(width: 4),
        ],
        Expanded(
          child: Text(summarized ? c.digest!.summary : c.preview,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: c.last.isHidden && !summarized ? TextStyle(color: theme.colorScheme.outline, fontStyle: FontStyle.italic) : null),
        ),
      ]),
      trailing: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.end, children: [
        Text(shortTime(c.last.sentTime),
            style: theme.textTheme.bodySmall?.copyWith(color: unread ? theme.colorScheme.primary : theme.colorScheme.outline)),
        const SizedBox(height: 4),
        if (unread)
          Badge(label: Text('${c.unread}'), backgroundColor: theme.colorScheme.primary, textColor: theme.colorScheme.onPrimary)
        else if (c.hidden > 0)
          Tooltip(
            message: '${c.hidden} hidden by the AI filter',
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              Icon(Icons.filter_alt_outlined, size: 14, color: theme.colorScheme.outline),
              Text('${c.hidden}', style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.outline)),
            ]),
          )
        else
          const SizedBox(height: 16),
      ]),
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
    final urgency = switch (digest.urgency) { Urgency.high => 'Urgent', Urgency.medium => 'Worth a look', Urgency.low => 'Nothing urgent' };
    final n = digest.count > 0 ? digest.count : loaded;
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 6),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 10, 12, 8),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Row(children: [
              Icon(Icons.summarize_outlined, size: 18, color: color),
              const SizedBox(width: 6),
              Expanded(child: Text('AI summary · ${_ago(digest.createdTime)}', style: theme.textTheme.labelMedium)),
              Text(urgency, style: theme.textTheme.labelMedium?.copyWith(color: color, fontWeight: FontWeight.w600)),
            ]),
            const SizedBox(height: 6),
            Text(digest.summary),
            Align(
              alignment: Alignment.centerRight,
              child: Text(open ? 'Hide messages' : 'Show ${n == 1 ? 'the message' : 'all $n messages'}',
                  style: theme.textTheme.labelMedium?.copyWith(color: theme.colorScheme.primary)),
            ),
          ]),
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
    final theme = Theme.of(context);
    final muted = theme.colorScheme.outline;
    final n = messages.length;
    final reasons = {for (final m in messages) if ((m.aiReason ?? '').isNotEmpty) m.aiReason!}.take(2).join('; ');
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: ActionChip(
          avatar: Icon(open ? Icons.expand_less : Icons.filter_alt_outlined, size: 18, color: muted),
          label: Text(
            open ? 'Hide again' : '$n ${n == 1 ? 'message' : 'messages'} hidden by AI${reasons.isEmpty ? '' : ' · $reasons'} · Show',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: muted),
          ),
          onPressed: onTap,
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
        final c = t != null && t.conversation.network == conversation.network && t.conversation.chatId == conversation.chatId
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
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                child: Text(c.label, style: theme.textTheme.titleMedium, maxLines: 1, overflow: TextOverflow.ellipsis),
              ),
              if (locked)
                const Padding(padding: EdgeInsets.fromLTRB(16, 4, 16, 0), child: Text('Read-only view: settings can’t be changed')),
              heading('AI check'),
              for (final h in digestHourChoices)
                option(
                  digestKey(h),
                  h == 0 ? 'Check each message' : 'Summary every ${h == 1 ? 'hour' : '$h hours'}',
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
                  child: Text('Messages waiting for a summary never notify on their own; the summary does, if urgent enough.',
                      style: theme.textTheme.bodySmall),
                ),
              const SizedBox(height: 8),
            ]),
          ),
        );
      },
    );
  }
}

/// One message in a chat: mine on the right, others on the left (with their name in groups).
class MessageBubble extends StatelessWidget {
  const MessageBubble({super.key, required this.message, required this.showSender, this.onAlwaysShow});

  static const alwaysShowKey = Key('always-show');

  final StoredMessage message;

  /// A group: name who wrote it.
  final bool showSender;

  /// Hidden folder: let this sender through from now on.
  final VoidCallback? onAlwaysShow;

  @override
  Widget build(BuildContext context) {
    final m = message;
    final theme = Theme.of(context);
    final mine = m.isOutgoing;
    final small = theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant);
    final width = MediaQuery.sizeOf(context).width;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: width * 0.8 > 560 ? 560 : width * 0.8),
        child: Container(
          margin: const EdgeInsets.symmetric(vertical: 3),
          padding: const EdgeInsets.fromLTRB(12, 8, 12, 6),
          decoration: BoxDecoration(
            color: mine ? theme.colorScheme.primaryContainer : theme.colorScheme.surfaceContainerHighest,
            borderRadius: BorderRadius.only(
              topLeft: const Radius.circular(16),
              topRight: const Radius.circular(16),
              bottomLeft: Radius.circular(mine ? 16 : 4),
              bottomRight: Radius.circular(mine ? 4 : 16),
            ),
          ),
          // As wide as the text needs (up to the limit), not the whole row.
          child: IntrinsicWidth(
              child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: [
            if (showSender && !mine)
              Text(m.senderLabel,
                  style: theme.textTheme.labelMedium?.copyWith(color: _tint(m.senderLabel, theme.brightness), fontWeight: FontWeight.w600)),
            Text(m.text, style: theme.textTheme.bodyLarge),
            if (m.isHidden && (m.aiReason ?? '').isNotEmpty) Text('AI: ${m.aiReason}', style: small?.copyWith(fontStyle: FontStyle.italic)),
            if (m.aiUnavailable) Text('AI filter unavailable, not checked', style: small?.copyWith(color: theme.colorScheme.error)),
            Text(_clock(m.sentTime), style: small, textAlign: TextAlign.right),
            if (onAlwaysShow != null)
              TextButton(key: alwaysShowKey, onPressed: onAlwaysShow, child: const Text('Always show this sender')),
          ])),
        ),
      ),
    );
  }
}

/// A conversation: all its messages as bubbles, oldest at the top, and a box to answer at the bottom. Messages
/// the AI hid fold into one row, and a summary stands in for the messages it covers; a tap opens either.
class ChatScreen extends StatefulWidget {
  const ChatScreen({super.key, required this.controller, required this.conversation});

  static const composerKey = Key('chat-composer');
  static const settingsKey = Key('chat-settings');
  static const sendKey = Key('chat-send');

  /// The row standing in for a timeline item (hidden messages or a summary).
  static Key foldKey(TimelineItem item) => Key('fold-${item.key}');

  final InboxController controller;
  final Conversation conversation;

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final _text = TextEditingController();
  bool _sending = false;
  ChatThread? _mine;

  /// Rows (hidden messages, summaries) opened to show their messages.
  final _open = <String>{};

  void _toggle(TimelineItem item) => setState(() => _open.contains(item.key) ? _open.remove(item.key) : _open.add(item.key));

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
        final network = conv.network.isEmpty ? '' : conv.network[0].toUpperCase() + conv.network.substring(1);
        final items = buildTimeline(messages, t?.digests ?? const []);
        final extra = t != null && (t.hasOlder || t.loadingOlder) ? 1 : 0;
        return Scaffold(
          appBar: AppBar(
            titleSpacing: 0,
            title: Row(children: [
              ChatAvatar(label: label, network: conv.network, radius: 18),
              const SizedBox(width: 12),
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(label, maxLines: 1, overflow: TextOverflow.ellipsis),
                  Text(current.digestHours > 0 ? '$network · AI summary every ${current.digestHours} h' : network,
                      style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant)),
                ]),
              ),
            ]),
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
          body: Column(children: [
            Expanded(
              child: t == null || (t.loading && messages.isEmpty)
                  ? const Center(child: CircularProgressIndicator())
                  : messages.isEmpty
                      ? const Center(child: Text('No messages here'))
                      : ListView.builder(
                          reverse: true,
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                          itemCount: items.length + extra,
                          itemBuilder: (context, i) {
                            if (i == items.length) {
                              return Center(
                                child: t.loadingOlder
                                    ? const Padding(
                                        padding: EdgeInsets.all(12),
                                        child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2)),
                                      )
                                    : TextButton(onPressed: c.loadOlderInChat, child: const Text('Load older')),
                              );
                            }
                            final item = items[i];
                            final older = i + 1 < items.length ? items[i + 1].messages.first : null;
                            final first = item.messages.last;
                            final body = _item(c, item, group);
                            if (older != null && _sameDay(older.sentTime, first.sentTime)) return body;
                            return Column(children: [
                              Padding(
                                padding: const EdgeInsets.symmetric(vertical: 8),
                                child: Chip(label: Text(_dayLabel(first.sentTime)), visualDensity: VisualDensity.compact),
                              ),
                              body,
                            ]);
                          },
                        ),
            ),
            if (t != null) _footer(context, t),
          ]),
        );
      },
    );
  }

  /// One timeline item: a message, or a folded row that opens to show its messages (oldest first).
  Widget _item(InboxController c, TimelineItem item, bool group) {
    Widget bubble(StoredMessage m) => MessageBubble(
          message: m,
          showSender: group,
          onAlwaysShow: m.isHidden && !c.readOnly ? () => c.alwaysShow(m) : null,
        );
    final open = _open.contains(item.key);
    final row = switch (item) {
      MessageItem() => null,
      HiddenRun(:final messages) => HiddenRow(key: ChatScreen.foldKey(item), messages: messages, open: open, onTap: () => _toggle(item)),
      SummaryBlock(:final digest, :final messages) =>
        SummaryRow(key: ChatScreen.foldKey(item), digest: digest, loaded: messages.length, open: open, onTap: () => _toggle(item)),
    };
    if (row == null) return bubble(item.messages.single);
    if (!open) return row;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [row, for (final m in item.messages.reversed) bubble(m)]);
  }

  Widget _footer(BuildContext context, ChatThread t) {
    final c = widget.controller;
    final theme = Theme.of(context);
    Widget note(String s) => Padding(
          padding: const EdgeInsets.all(12),
          child: Text(s, textAlign: TextAlign.center, style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.outline)),
        );
    if (c.readOnly) return note('Read-only view: replies are off');
    if (!t.canReply) return note('This chat came in through the forwarder, so it cannot be answered from here');
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(8, 4, 8, 8),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          if (t.replyError != null)
            Padding(padding: const EdgeInsets.only(bottom: 4), child: Text(t.replyError!, style: TextStyle(color: theme.colorScheme.error))),
          Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
            Expanded(
              child: TextField(
                key: ChatScreen.composerKey,
                controller: _text,
                minLines: 1,
                maxLines: 5,
                maxLength: 4000,
                textCapitalization: TextCapitalization.sentences,
                decoration: InputDecoration(
                  hintText: 'Message',
                  counterText: '',
                  filled: true,
                  isDense: true,
                  border: OutlineInputBorder(borderRadius: BorderRadius.circular(24), borderSide: BorderSide.none),
                  contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
                ),
              ),
            ),
            const SizedBox(width: 6),
            IconButton.filled(
              key: ChatScreen.sendKey,
              tooltip: 'Send',
              onPressed: _sending ? null : _send,
              icon: _sending
                  ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                  : const Icon(Icons.send),
            ),
          ]),
        ]),
      ),
    );
  }
}
