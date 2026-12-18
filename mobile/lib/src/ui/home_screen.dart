import 'package:flutter/material.dart';

import '../controller.dart';
import '../models.dart';
import 'message_tile.dart';

class HomeScreen extends StatefulWidget {
  const HomeScreen({super.key, required this.controller, required this.onSignOut, this.demo = false});

  static const instructionsKey = Key('ai-instructions');

  final InboxController controller;
  final VoidCallback onSignOut;

  /// Running on built-in sample data.
  final bool demo;

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  int _tab = 0;

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return ListenableBuilder(
      listenable: c,
      builder: (context, _) => Scaffold(
        appBar: AppBar(
          title: const Text('Sieve'),
          actions: [
            if (widget.demo)
              Padding(
                padding: const EdgeInsets.only(right: 12),
                child: Chip(label: const Text('DEMO'), visualDensity: VisualDensity.compact),
              ),
            Padding(
              padding: const EdgeInsets.only(right: 16),
              child: Tooltip(
                message: c.live ? 'Live' : 'Offline, reconnecting',
                child: Icon(Icons.circle, size: 12, color: c.live ? Colors.green : Colors.grey),
              ),
            ),
          ],
        ),
        body: Column(children: [
          if (c.error != null)
            Material(
              color: Theme.of(context).colorScheme.errorContainer,
              child: ListTile(
                dense: true,
                title: Text(c.error!),
                trailing: c.unauthorized
                    ? TextButton(onPressed: widget.onSignOut, child: const Text('Fix'))
                    : IconButton(icon: const Icon(Icons.refresh), onPressed: c.refresh),
              ),
            ),
          Expanded(child: switch (_tab) {
            0 => _MessageList(controller: c, view: Folder.inbox),
            1 => _MessageList(controller: c, view: Folder.hidden),
            2 => _ContactsTab(controller: c),
            _ => _SettingsTab(controller: c, onSignOut: widget.onSignOut),
          }),
        ]),
        bottomNavigationBar: NavigationBar(
          selectedIndex: _tab,
          onDestinationSelected: (i) => setState(() => _tab = i),
          destinations: [
            const NavigationDestination(icon: Icon(Icons.inbox), label: 'Inbox'),
            NavigationDestination(
              icon: Badge(
                isLabelVisible: c.hidden.isNotEmpty,
                label: Text('${c.hidden.length}'),
                child: const Icon(Icons.filter_alt),
              ),
              label: 'Hidden',
            ),
            const NavigationDestination(icon: Icon(Icons.people), label: 'Contacts'),
            const NavigationDestination(icon: Icon(Icons.settings), label: 'Settings'),
          ],
        ),
      ),
    );
  }
}

class _MessageList extends StatelessWidget {
  const _MessageList({required this.controller, required this.view});

  final InboxController controller;
  final Folder view;

  @override
  Widget build(BuildContext context) {
    final items = view == Folder.inbox ? controller.inbox : controller.hidden;
    return RefreshIndicator(
      onRefresh: controller.refresh,
      child: items.isEmpty
          ? ListView(children: [
              const SizedBox(height: 120),
              Center(child: Text(view == Folder.inbox ? 'No messages yet' : 'Nothing hidden')),
            ])
          : ListView.separated(
              itemCount: items.length + 1,
              separatorBuilder: (_, _) => const Divider(height: 1),
              itemBuilder: (context, i) {
                if (i == items.length) {
                  return TextButton(onPressed: () => controller.loadMore(view), child: const Text('Load older'));
                }
                final m = items[i];
                return MessageTile(
                  message: m,
                  onAlwaysShow: view == Folder.hidden ? () => controller.alwaysShow(m) : null,
                );
              },
            ),
    );
  }
}

class _ContactsTab extends StatelessWidget {
  const _ContactsTab({required this.controller});

  final InboxController controller;

  @override
  Widget build(BuildContext context) {
    final senders = controller.senders;
    final defaultName = controller.settings?.defaultPolicy.name.toUpperCase() ?? 'default';
    if (senders.isEmpty) return const Center(child: Text('Contacts appear here after their first message'));
    return ListView.builder(
      itemCount: senders.length,
      itemBuilder: (context, i) {
        final s = senders[i];
        final current = controller.policyFor(s);
        return Card(
          margin: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(s.label, style: Theme.of(context).textTheme.titleMedium),
              Text('${s.network} · ${s.messageCount} messages · ${s.blockedCount} blocked',
                  style: Theme.of(context).textTheme.bodySmall),
              const SizedBox(height: 8),
              SegmentedButton<int>(
                showSelectedIcon: false,
                segments: [
                  ButtonSegment(value: -1, label: Text('Default', semanticsLabel: 'Default ($defaultName)')),
                  const ButtonSegment(value: 0, label: Text('Allow')),
                  const ButtonSegment(value: 1, label: Text('AI')),
                  const ButtonSegment(value: 2, label: Text('Block')),
                ],
                selected: {current == null ? -1 : current.index},
                onSelectionChanged: (sel) {
                  final v = sel.single;
                  controller.setSenderPolicy(s, v < 0 ? null : Policy.values[v]);
                },
              ),
            ]),
          ),
        );
      },
    );
  }
}

class _SettingsTab extends StatefulWidget {
  const _SettingsTab({required this.controller, required this.onSignOut});

  final InboxController controller;
  final VoidCallback onSignOut;

  @override
  State<_SettingsTab> createState() => _SettingsTabState();
}

class _SettingsTabState extends State<_SettingsTab> {
  late final _instructions = TextEditingController(text: widget.controller.settings?.aiInstructions ?? '');
  late Policy _default = widget.controller.settings?.defaultPolicy ?? Policy.ai;

  @override
  void dispose() {
    _instructions.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        Text('Unknown senders', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        DropdownButtonFormField<Policy>(
          initialValue: _default,
          decoration: const InputDecoration(border: OutlineInputBorder()),
          items: const [
            DropdownMenuItem(value: Policy.allow, child: Text('Show everything')),
            DropdownMenuItem(value: Policy.ai, child: Text('Let AI decide')),
            DropdownMenuItem(value: Policy.block, child: Text('Block')),
          ],
          onChanged: (p) => setState(() => _default = p ?? _default),
        ),
        const SizedBox(height: 24),
        Text('AI filter instructions', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        TextField(
          key: HomeScreen.instructionsKey,
          controller: _instructions,
          minLines: 3,
          maxLines: 8,
          decoration: const InputDecoration(
            border: OutlineInputBorder(),
            hintText: 'e.g. Show anything that needs my reply or action today. Hide promotions and group chatter.',
          ),
        ),
        const SizedBox(height: 16),
        FilledButton(
          onPressed: () async {
            await c.saveSettings(Settings(defaultPolicy: _default, aiInstructions: _instructions.text.trim()));
            if (context.mounted && c.error == null) {
              ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Saved')));
            }
          },
          child: const Text('Save'),
        ),
        const Divider(height: 48),
        ListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Server'),
          subtitle: Text(c.api.base.toString()),
          trailing: TextButton(onPressed: widget.onSignOut, child: const Text('Sign out')),
        ),
      ],
    );
  }
}
