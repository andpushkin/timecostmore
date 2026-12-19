import 'package:flutter/material.dart';

import '../models.dart';

String _time(DateTime t) {
  final now = DateTime.now();
  String two(int n) => n.toString().padLeft(2, '0');
  final hm = '${two(t.hour)}:${two(t.minute)}';
  if (t.year == now.year && t.month == now.month && t.day == now.day) return hm;
  return '${two(t.day)}.${two(t.month)} $hm';
}

class MessageTile extends StatelessWidget {
  const MessageTile({super.key, required this.message, this.onAlwaysShow, this.onReply});

  static const alwaysShowKey = Key('always-show');

  final StoredMessage message;
  final VoidCallback? onAlwaysShow;
  final VoidCallback? onReply;

  @override
  Widget build(BuildContext context) {
    final m = message;
    final theme = Theme.of(context);
    final small = theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant);
    return ListTile(
      leading: CircleAvatar(child: Text(m.network.isEmpty ? '?' : m.network[0].toUpperCase())),
      title: Row(children: [
        Expanded(child: Text(m.senderLabel, overflow: TextOverflow.ellipsis)),
        Text(_time(m.sentTime), style: small),
      ]),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (m.chatName != null && m.chatName != m.senderName) Text('in ${m.chatName} · ${m.network}', style: small),
          const SizedBox(height: 2),
          Text(m.text, style: theme.textTheme.bodyMedium),
          if (m.aiReason != null && m.aiReason!.isNotEmpty) Text('AI: ${m.aiReason}', style: small),
          if (m.aiUnavailable) Text('AI filter unavailable, not checked', style: small?.copyWith(color: theme.colorScheme.error)),
          if (onReply != null || onAlwaysShow != null)
            Wrap(children: [
              if (onReply != null)
                TextButton.icon(onPressed: onReply, icon: const Icon(Icons.reply, size: 18), label: const Text('Reply')),
              if (onAlwaysShow != null)
                TextButton(key: alwaysShowKey, onPressed: onAlwaysShow, child: const Text('Always show this sender')),
            ]),
        ],
      ),
      isThreeLine: true,
    );
  }
}
