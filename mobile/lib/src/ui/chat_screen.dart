import 'dart:async';

import 'package:flutter/material.dart';

import '../controller.dart';
import '../models.dart';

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
    return ListTile(
      onTap: onTap,
      leading: ChatAvatar(label: c.label, network: c.network),
      title: Text(c.label,
          maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(fontWeight: unread ? FontWeight.bold : FontWeight.w500)),
      subtitle: Row(children: [
        if (c.digest != null && c.digest!.toId >= c.last.id) ...[
          Icon(Icons.summarize_outlined, size: 16, color: _urgencyColor(theme, c.digest!.urgency)),
          const SizedBox(width: 4),
        ],
        Expanded(
          child: Text(c.digest != null && c.digest!.toId >= c.last.id ? c.digest!.summary : c.preview,
              maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
      ]),
      trailing: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.end, children: [
        Text(shortTime(c.last.sentTime),
            style: theme.textTheme.bodySmall?.copyWith(color: unread ? theme.colorScheme.primary : theme.colorScheme.outline)),
        const SizedBox(height: 4),
        if (unread)
          Badge(label: Text('${c.unread}'), backgroundColor: theme.colorScheme.primary, textColor: theme.colorScheme.onPrimary)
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

/// The AI's latest summary of a group chat, pinned above its messages.
class DigestCard extends StatelessWidget {
  const DigestCard({super.key, required this.digest, required this.everyHours});

  final Digest digest;

  /// How often the chat is summarized (0: no longer).
  final int everyHours;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final color = _urgencyColor(theme, digest.urgency);
    final urgency = switch (digest.urgency) { Urgency.high => 'Urgent', Urgency.medium => 'Worth a look', Urgency.low => 'Nothing urgent' };
    return Card(
      margin: const EdgeInsets.fromLTRB(10, 8, 10, 0),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 10, 12, 12),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            Icon(Icons.summarize_outlined, size: 18, color: color),
            const SizedBox(width: 6),
            Expanded(
              child: Text('AI summary · ${_ago(digest.createdTime)}${everyHours > 0 ? ' · every $everyHours h' : ''}',
                  style: theme.textTheme.labelMedium),
            ),
            Text(urgency, style: theme.textTheme.labelMedium?.copyWith(color: color, fontWeight: FontWeight.w600)),
          ]),
          const SizedBox(height: 6),
          Text(digest.summary),
        ]),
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

/// A conversation: its messages as bubbles, oldest at the top, and a box to answer at the bottom.
class ChatScreen extends StatefulWidget {
  const ChatScreen({super.key, required this.controller, required this.conversation, required this.view});

  static const composerKey = Key('chat-composer');
  static const settingsKey = Key('chat-settings');
  static const sendKey = Key('chat-send');

  final InboxController controller;
  final Conversation conversation;
  final Folder view;

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final _text = TextEditingController();
  bool _sending = false;
  ChatThread? _mine;

  @override
  void initState() {
    super.initState();
    // After this frame: opening notifies listeners, which must not happen while the route is being built.
    scheduleMicrotask(() async {
      if (!mounted) return;
      final open = widget.controller.openChat(widget.conversation, widget.view);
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
        final t = open != null && open.view == widget.view && open.conversation.network == conv.network && open.conversation.chatId == conv.chatId
            ? open
            : null;
        final messages = t?.messages ?? const <StoredMessage>[];
        final label = t?.conversation.label ?? conv.label;
        final current = t?.conversation ?? conv;
        final group = (current.group ?? false) || messages.any((m) => !m.isOutgoing && m.senderLabel != label);
        final network = conv.network.isEmpty ? '' : conv.network[0].toUpperCase() + conv.network.substring(1);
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
                  Text(
                      widget.view == Folder.hidden
                          ? '$network · hidden by the AI filter'
                          : current.digestHours > 0
                              ? '$network · AI summary every ${current.digestHours} h'
                              : network,
                      style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant)),
                ]),
              ),
            ]),
            actions: [
              if (widget.view == Folder.inbox)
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
            if (widget.view == Folder.inbox && current.digest != null)
              DigestCard(digest: current.digest!, everyHours: current.digestHours),
            Expanded(
              child: t == null || (t.loading && messages.isEmpty)
                  ? const Center(child: CircularProgressIndicator())
                  : messages.isEmpty
                      ? Center(child: Text(widget.view == Folder.hidden ? 'Nothing hidden here' : 'No messages here'))
                      : ListView.builder(
                          reverse: true,
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                          itemCount: messages.length + extra,
                          itemBuilder: (context, i) {
                            if (i == messages.length) {
                              return Center(
                                child: t.loadingOlder
                                    ? const Padding(
                                        padding: EdgeInsets.all(12),
                                        child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2)),
                                      )
                                    : TextButton(onPressed: c.loadOlderInChat, child: const Text('Load older')),
                              );
                            }
                            final m = messages[i];
                            final older = i + 1 < messages.length ? messages[i + 1] : null;
                            final newDay = older == null || !_sameDay(older.sentTime, m.sentTime);
                            final bubble = MessageBubble(
                              message: m,
                              showSender: group,
                              onAlwaysShow: m.isHidden && !c.readOnly ? () => c.alwaysShow(m) : null,
                            );
                            if (!newDay) return bubble;
                            return Column(children: [
                              Padding(
                                padding: const EdgeInsets.symmetric(vertical: 8),
                                child: Chip(label: Text(_dayLabel(m.sentTime)), visualDensity: VisualDensity.compact),
                              ),
                              bubble,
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

  Widget _footer(BuildContext context, ChatThread t) {
    final c = widget.controller;
    final theme = Theme.of(context);
    Widget note(String s) => Padding(
          padding: const EdgeInsets.all(12),
          child: Text(s, textAlign: TextAlign.center, style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.outline)),
        );
    if (t.view == Folder.hidden) return const SizedBox.shrink();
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
