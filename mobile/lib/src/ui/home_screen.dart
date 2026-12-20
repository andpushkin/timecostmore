import 'dart:math';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../api.dart';
import '../controller.dart';
import '../models.dart';
import '../push.dart';
import 'accounts_screen.dart';
import 'chat_screen.dart';
import 'palette.dart';

class HomeScreen extends StatefulWidget {
  const HomeScreen({
    super.key,
    required this.controller,
    required this.onSignOut,
    this.demo = false,
    this.onViewAccount,
    this.onBackToOwn,
  });

  static const instructionsKey = Key('ai-instructions');
  static const forwarderKey = Key('forwarder-token');
  static const notificationsKey = Key('notifications');
  static const pushKey = Key('push');
  static const promptKey = Key('contact-prompt');
  static const contextKey = Key('ai-context');
  static const welcomeKey = Key('welcome');
  static const searchKey = Key('chat-search');
  static const allFilterKey = Key('filter-all');
  static const unreadFilterKey = Key('filter-unread');
  static Key networkFilterKey(String network) => Key('filter-network-$network');
  static const directFilterKey = Key('filter-direct');
  static const groupsFilterKey = Key('filter-groups');

  /// From this width on, the chat opens beside the list (computers, tablets in landscape).
  static const wideWidth = 900.0;

  /// The chat list beside the open chat, and the border between them that the mouse drags to resize it.
  static const listPaneKey = Key('list-pane');
  static const splitterKey = Key('list-splitter');
  static const minListWidth = 280.0;
  static const minChatWidth = 400.0;

  final InboxController controller;
  final VoidCallback onSignOut;

  /// Running on built-in sample data.
  final bool demo;

  /// Super account: switch to a read-only session in another account.
  final void Function(AuthSession)? onViewAccount;

  /// Leave a read-only view and return to the super account.
  final VoidCallback? onBackToOwn;

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  static const _accountsTab = 2;

  int _tab = 0;

  /// Once the user picks a tab, we stop steering them to Accounts.
  bool _chose = false;

  /// Wide screens: the chat open next to the list.
  Conversation? _open;

  /// The chat list's width while its border is being dragged.
  double? _dragWidth;

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_steer);
    _steer();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_steer);
    super.dispose();
  }

  /// A new account has nothing connected yet: open on Accounts so connecting is the first thing they see.
  void _steer() {
    final c = widget.controller;
    if (_chose || _tab == _accountsTab || c.networks.isEmpty || c.anyConnected) return;
    _chose = true;
    if (mounted) setState(() => _tab = _accountsTab);
  }

  void _pick(int i) => setState(() {
    _chose = true;
    _tab = i;
  });

  static const _titles = ['Chats', 'Contacts', 'Accounts', 'Settings'];

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return ListenableBuilder(
      listenable: c,
      builder: (context, _) => LayoutBuilder(
        builder: (context, box) =>
            box.maxWidth >= HomeScreen.wideWidth ? _wide(context, c, box.maxWidth) : _narrow(context, c),
      ),
    );
  }

  Widget _liveDot(InboxController c) => Tooltip(
    message: c.live ? 'Live' : 'Offline, reconnecting',
    child: Icon(Icons.circle, size: 10, color: c.live ? Palette.of(context).badge : Colors.grey),
  );

  Widget? _demoChip() => widget.demo ? const Chip(label: Text('DEMO'), visualDensity: VisualDensity.compact) : null;

  /// Read-only view and connection problems, above everything else.
  List<Widget> _banners(BuildContext context, InboxController c) => [
    if (c.account?.readOnly ?? false)
      Material(
        color: Theme.of(context).colorScheme.tertiaryContainer,
        child: ListTile(
          dense: true,
          leading: const Icon(Icons.visibility),
          title: Text('Viewing ${_name(c.account!)} (read-only)'),
          trailing: TextButton(onPressed: widget.onBackToOwn, child: const Text('Back to my account')),
        ),
      ),
    if (c.error != null)
      Material(
        color: Theme.of(context).colorScheme.errorContainer,
        child: ListTile(
          dense: true,
          title: Text(c.error!),
          trailing: c.unauthorized
              ? TextButton(onPressed: widget.onSignOut, child: const Text('Sign in'))
              : IconButton(icon: const Icon(Icons.refresh), onPressed: c.refresh),
        ),
      ),
  ];

  Widget _section(InboxController c) => switch (_tab) {
    1 => _ContactsTab(controller: c),
    _accountsTab => AccountsView(controller: c),
    _ => _SettingsTab(
      controller: c,
      onSignOut: widget.onSignOut,
      onViewAccount: widget.onViewAccount,
      onBackToOwn: widget.onBackToOwn,
    ),
  };

  Widget _messagesIcon(InboxController c, IconData icon) => Badge(
    isLabelVisible: c.unreadChats > 0,
    label: Text('${c.unreadChats}'),
    backgroundColor: Palette.of(context).badge,
    child: Icon(icon),
  );

  Widget _accountsIcon(InboxController c, IconData icon) =>
      Badge(isLabelVisible: c.networks.isNotEmpty && !c.anyConnected, child: Icon(icon));

  /// Phones: one screen at a time, sections at the bottom (like WhatsApp on a phone); a chat opens full screen.
  Widget _narrow(BuildContext context, InboxController c) {
    final p = Palette.of(context);
    return Scaffold(
      appBar: AppBar(
        backgroundColor: p.list,
        title: Text(
          _tab == 0 ? 'Sieve' : _titles[_tab],
          style: TextStyle(color: _tab == 0 ? p.accent : p.text, fontWeight: FontWeight.w600),
        ),
        actions: [
          if (_demoChip() case final chip?) Padding(padding: const EdgeInsets.only(right: 12), child: chip),
          Padding(padding: const EdgeInsets.only(right: 16), child: _liveDot(c)),
        ],
      ),
      body: Column(
        children: [
          ..._banners(context, c),
          Expanded(
            child: _tab == 0
                ? _ChatList(
                    controller: c,
                    onOpen: (conv) => Navigator.push(
                      context,
                      MaterialPageRoute<void>(
                        builder: (_) => ChatScreen(controller: c, conversation: conv),
                      ),
                    ),
                  )
                : _section(c),
          ),
        ],
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab,
        onDestinationSelected: _pick,
        destinations: [
          NavigationDestination(
            icon: _messagesIcon(c, Icons.chat_bubble_outline),
            selectedIcon: _messagesIcon(c, Icons.chat_bubble),
            label: 'Messages',
          ),
          const NavigationDestination(
            icon: Icon(Icons.people_outline),
            selectedIcon: Icon(Icons.people),
            label: 'Contacts',
          ),
          NavigationDestination(icon: _accountsIcon(c, Icons.link), label: 'Accounts'),
          const NavigationDestination(
            icon: Icon(Icons.settings_outlined),
            selectedIcon: Icon(Icons.settings),
            label: 'Settings',
          ),
        ],
      ),
    );
  }

  /// Computers: sections on the left edge, the chat list, and the open chat beside it (like WhatsApp Web).
  Widget _wide(BuildContext context, InboxController c, double width) {
    final p = Palette.of(context);
    final open = _open;
    final Widget content;
    if (_tab == 0) {
      content = LayoutBuilder(builder: (context, box) {
        const grip = 9.0;
        final widest = max(HomeScreen.minListWidth, box.maxWidth - grip - HomeScreen.minChatWidth);
        double fit(double w) => w.clamp(HomeScreen.minListWidth, widest);
        final listWidth = fit(_dragWidth ?? c.listWidth ?? (width * 0.3).clamp(320.0, 440.0));
        return Row(
          children: [
            SizedBox(
              key: HomeScreen.listPaneKey,
              width: listWidth,
              child: Column(
                children: [
                  Container(
                    color: p.list,
                    padding: const EdgeInsets.fromLTRB(20, 16, 16, 4),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Chats',
                            style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w600),
                          ),
                        ),
                        if (_demoChip() case final chip?) Padding(padding: const EdgeInsets.only(right: 12), child: chip),
                        _liveDot(c),
                      ],
                    ),
                  ),
                  Expanded(
                    child: _ChatList(controller: c, selected: open, onOpen: (conv) => setState(() => _open = conv)),
                  ),
                ],
              ),
            ),
            // Drag to resize the list (kept for next time); a double click goes back to the automatic width.
            MouseRegion(
              cursor: SystemMouseCursors.resizeColumn,
              child: GestureDetector(
                key: HomeScreen.splitterKey,
                behavior: HitTestBehavior.opaque,
                dragStartBehavior: DragStartBehavior.down,
                onHorizontalDragStart: (_) => setState(() => _dragWidth = listWidth),
                onHorizontalDragUpdate: (d) => setState(() => _dragWidth = fit((_dragWidth ?? listWidth) + d.delta.dx)),
                onHorizontalDragEnd: (_) {
                  final w = _dragWidth;
                  setState(() => _dragWidth = null);
                  if (w != null) c.setListWidth(w);
                },
                onDoubleTap: () => c.setListWidth(null),
                child: const SizedBox(width: grip, child: Center(child: VerticalDivider(width: 1))),
              ),
            ),
            Expanded(
              child: open == null
                  ? const _Welcome(key: HomeScreen.welcomeKey)
                  : ChatScreen(
                      key: ValueKey('chat-${open.network}-${open.chatId}'),
                      controller: c,
                      conversation: open,
                      embedded: true,
                    ),
            ),
          ],
        );
      });
    } else {
      content = Scaffold(
        appBar: AppBar(automaticallyImplyLeading: false, title: Text(_titles[_tab])),
        body: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 760), child: _section(c)),
        ),
      );
    }
    return Scaffold(
      body: Row(
        children: [
          NavigationRail(
            selectedIndex: _tab,
            onDestinationSelected: _pick,
            labelType: NavigationRailLabelType.all,
            leading: Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: CircleAvatar(
                radius: 20,
                backgroundColor: p.accent,
                child: const Icon(Icons.chat, color: Colors.white, size: 20),
              ),
            ),
            destinations: [
              NavigationRailDestination(
                icon: _messagesIcon(c, Icons.chat_bubble_outline),
                selectedIcon: _messagesIcon(c, Icons.chat_bubble),
                label: const Text('Messages'),
              ),
              const NavigationRailDestination(
                icon: Icon(Icons.people_outline),
                selectedIcon: Icon(Icons.people),
                label: Text('Contacts'),
              ),
              NavigationRailDestination(icon: _accountsIcon(c, Icons.link), label: const Text('Accounts')),
              const NavigationRailDestination(
                icon: Icon(Icons.settings_outlined),
                selectedIcon: Icon(Icons.settings),
                label: Text('Settings'),
              ),
            ],
          ),
          const VerticalDivider(width: 1),
          Expanded(
            child: Column(
              children: [
                ..._banners(context, c),
                Expanded(child: content),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Wide screens, no chat open yet.
class _Welcome extends StatelessWidget {
  const _Welcome({super.key});

  @override
  Widget build(BuildContext context) {
    final p = Palette.of(context);
    final theme = Theme.of(context);
    return ColoredBox(
      color: p.panel,
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.forum_outlined, size: 96, color: p.muted.withValues(alpha: 0.5)),
              const SizedBox(height: 20),
              Text('Sieve', style: theme.textTheme.headlineSmall?.copyWith(color: p.text)),
              const SizedBox(height: 8),
              Text(
                'Pick a chat on the left to read it.\nMessages the AI hid fold into one row inside each chat: tap it to see them.',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodyMedium?.copyWith(color: p.muted),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Every chat, in the controller's order, with a search box and filters (Unread; messenger; direct or group chats)
/// that apply as they are picked; a tap opens one.
class _ChatList extends StatefulWidget {
  const _ChatList({required this.controller, required this.onOpen, this.selected});

  final InboxController controller;
  final ValueChanged<Conversation> onOpen;

  /// The chat open beside the list (wide screens).
  final Conversation? selected;

  @override
  State<_ChatList> createState() => _ChatListState();
}

class _ChatListState extends State<_ChatList> {
  final _search = TextEditingController();
  bool _unreadOnly = false;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = Palette.of(context);
    final q = _search.text.trim().toLowerCase();
    final ctl = widget.controller;
    final all = ctl.conversations;
    final chats = [
      for (final c in all)
        if ((!_unreadOnly || c.unread > 0) &&
            ctl.passesFilters(c) &&
            (q.isEmpty || c.label.toLowerCase().contains(q) || c.preview.toLowerCase().contains(q)))
          c,
    ];
    // A messenger chip only when there is more than one to choose from (and for one still picked).
    final networks = {for (final c in all) c.network, ...ctl.networkFilter}.toList()..sort();
    final filtering = ctl.networkFilter.isNotEmpty || ctl.groupFilter.isNotEmpty;
    final sel = widget.selected;
    Widget filter(Key key, String label, bool selected, VoidCallback onTap) => ChoiceChip(
      key: key,
      label: Text(label),
      selected: selected,
      showCheckmark: false,
      shape: const StadiumBorder(),
      side: BorderSide.none,
      backgroundColor: p.panel,
      selectedColor: p.accent.withValues(alpha: 0.18),
      labelStyle: TextStyle(color: selected ? p.accent : p.muted, fontWeight: FontWeight.w500),
      onSelected: (_) => onTap(),
    );
    Widget check(Key key, String label, bool selected, VoidCallback onTap, {IconData? icon, Color? iconColor}) => FilterChip(
      key: key,
      avatar: icon == null || selected ? null : Icon(icon, size: 16, color: iconColor),
      label: Text(label),
      selected: selected,
      showCheckmark: true,
      checkmarkColor: p.accent,
      shape: const StadiumBorder(),
      side: BorderSide.none,
      backgroundColor: p.panel,
      selectedColor: p.accent.withValues(alpha: 0.18),
      labelStyle: TextStyle(color: selected ? p.accent : p.muted, fontWeight: FontWeight.w500),
      onSelected: (_) => onTap(),
    );
    return ColoredBox(
      color: p.list,
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 8, 12, 4),
            child: TextField(
              key: HomeScreen.searchKey,
              controller: _search,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                hintText: 'Search',
                prefixIcon: const Icon(Icons.search, size: 20),
                suffixIcon: q.isEmpty
                    ? null
                    : IconButton(icon: const Icon(Icons.close, size: 18), onPressed: () => setState(_search.clear)),
                filled: true,
                fillColor: p.panel,
                isDense: true,
                border: OutlineInputBorder(borderRadius: BorderRadius.circular(24), borderSide: BorderSide.none),
              ),
            ),
          ),
          // Wraps onto a second line when it doesn't fit, so every chip stays in view (with a mouse a row that
          // scrolls sideways can't be scrolled).
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 4, 12, 4),
            child: Align(
              alignment: Alignment.centerLeft,
              child: Wrap(
                spacing: 8,
                runSpacing: 6,
                children: [
                  filter(HomeScreen.allFilterKey, 'All', !_unreadOnly, () => setState(() => _unreadOnly = false)),
                  filter(HomeScreen.unreadFilterKey, 'Unread', _unreadOnly, () => setState(() => _unreadOnly = true)),
                  if (networks.length > 1)
                    for (final n in networks)
                      check(
                        HomeScreen.networkFilterKey(n),
                        networkName(n),
                        ctl.networkFilter.contains(n),
                        () => ctl.toggleNetworkFilter(n),
                        icon: networkIcon(n),
                        iconColor: networkColor(n),
                      ),
                  check(HomeScreen.directFilterKey, 'Direct', ctl.groupFilter.contains(false), () => ctl.toggleGroupFilter(false),
                      icon: Icons.person_outline),
                  check(HomeScreen.groupsFilterKey, 'Groups', ctl.groupFilter.contains(true), () => ctl.toggleGroupFilter(true),
                      icon: Icons.group_outlined),
                ],
              ),
            ),
          ),
          Expanded(
            child: RefreshIndicator(
              onRefresh: widget.controller.refresh,
              child: chats.isEmpty
                  ? ListView(
                      children: [
                        const SizedBox(height: 120),
                        Center(
                          child: Text(
                            all.isEmpty
                                ? 'No messages yet'
                                : filtering
                                ? 'No chats match the filters'
                                : (_unreadOnly && q.isEmpty ? 'No unread chats' : 'No chats found'),
                            style: TextStyle(color: p.muted),
                          ),
                        ),
                      ],
                    )
                  : ListView.builder(
                      itemCount: chats.length,
                      itemBuilder: (context, i) => ConversationTile(
                        key: Key('conversation-${chats[i].network}-${chats[i].chatId}'),
                        conversation: chats[i],
                        selected: sel != null && sel.network == chats[i].network && sel.chatId == chats[i].chatId,
                        onTap: () => widget.onOpen(chats[i]),
                      ),
                    ),
            ),
          ),
        ],
      ),
    );
  }
}

class _ContactsTab extends StatefulWidget {
  const _ContactsTab({required this.controller});

  final InboxController controller;

  @override
  State<_ContactsTab> createState() => _ContactsTabState();
}

class _ContactsTabState extends State<_ContactsTab> {
  bool _chats = false;

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final defaultName = c.settings?.defaultPolicy.name.toUpperCase() ?? 'default';
    final theme = Theme.of(context);
    Future<void> editPrompt(Scope scope, String network, String key, String title) async {
      final text = await _askPrompt(context, title, c.promptFor(scope, network, key));
      if (text != null) await c.setPrompt(scope, network, key, text);
    }

    Widget card({
      required Key key,
      required String network,
      required String title,
      required String subtitle,
      required Policy? current,
      required ValueChanged<Policy?>? onChanged,
      String? prompt,
      VoidCallback? onEditPrompt,
    }) => Card(
      key: key,
      margin: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                ChatAvatar(label: title, network: network, radius: 18),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(title, style: theme.textTheme.titleMedium, maxLines: 1, overflow: TextOverflow.ellipsis),
                      Row(
                        children: [
                          NetworkTag(network),
                          Flexible(child: Text(' · $subtitle', style: theme.textTheme.bodySmall)),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            PolicyPicker(current: current, defaultName: defaultName, onChanged: onChanged),
            if (prompt != null)
              InkWell(
                onTap: onEditPrompt,
                child: Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Icon(Icons.auto_awesome, size: 16, color: theme.colorScheme.primary),
                      const SizedBox(width: 8),
                      Expanded(child: Text(prompt, style: theme.textTheme.bodyMedium)),
                      if (onEditPrompt != null) Icon(Icons.edit, size: 16, color: theme.colorScheme.outline),
                    ],
                  ),
                ),
              )
            else if (onEditPrompt != null)
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  onPressed: onEditPrompt,
                  icon: const Icon(Icons.auto_awesome, size: 16),
                  label: const Text('Add AI prompt'),
                ),
              ),
          ],
        ),
      ),
    );

    final Widget list;
    if (_chats) {
      list = c.chats.isEmpty
          ? const Center(child: Text('Chats and channels appear here after their first message'))
          : ListView.builder(
              itemCount: c.chats.length,
              itemBuilder: (context, i) {
                final chat = c.chats[i];
                return card(
                  key: Key('chat-${chat.chatId}'),
                  network: chat.network,
                  title: chat.label,
                  subtitle: '${chat.messageCount} messages',
                  current: c.policyForChat(chat),
                  onChanged: c.readOnly ? null : (p) => c.setChatPolicy(chat, p),
                  prompt: c.promptFor(Scope.chat, chat.network, chat.chatId),
                  onEditPrompt: c.readOnly ? null : () => editPrompt(Scope.chat, chat.network, chat.chatId, chat.label),
                );
              },
            );
    } else {
      list = c.senders.isEmpty
          ? const Center(child: Text('Contacts appear here after their first message'))
          : ListView.builder(
              itemCount: c.senders.length,
              itemBuilder: (context, i) {
                final s = c.senders[i];
                return card(
                  key: Key('sender-${s.network}-${s.senderId}'),
                  network: s.network,
                  title: s.label,
                  subtitle: '${s.messageCount} messages · ${s.blockedCount} blocked',
                  current: c.policyFor(s),
                  onChanged: c.readOnly ? null : (p) => c.setSenderPolicy(s, p),
                  prompt: c.promptFor(Scope.sender, s.network, s.senderId),
                  onEditPrompt: c.readOnly ? null : () => editPrompt(Scope.sender, s.network, s.senderId, s.label),
                );
              },
            );
    }
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 12, 12, 4),
          child: SegmentedButton<bool>(
            segments: const [
              ButtonSegment(value: false, label: Text('People'), icon: Icon(Icons.person)),
              ButtonSegment(value: true, label: Text('Chats'), icon: Icon(Icons.forum)),
            ],
            selected: {_chats},
            onSelectionChanged: (s) => setState(() => _chats = s.single),
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Text(
            _chats
                ? 'A rule for a chat covers everyone in it. A rule for a person wins over the chat rule.'
                : 'Allow: always show. AI: let the AI decide. Block: never show.',
            style: theme.textTheme.bodySmall,
          ),
        ),
        Expanded(child: list),
      ],
    );
  }
}

/// Asks for one contact's AI prompt. Returns the new text ('' to remove it), or null when cancelled.
Future<String?> _askPrompt(BuildContext context, String who, String? current) => showDialog<String>(
  context: context,
  builder: (_) => _PromptDialog(who: who, current: current),
);

class _PromptDialog extends StatefulWidget {
  const _PromptDialog({required this.who, required this.current});

  final String who;
  final String? current;

  @override
  State<_PromptDialog> createState() => _PromptDialogState();
}

class _PromptDialogState extends State<_PromptDialog> {
  late final _text = TextEditingController(text: widget.current ?? '');

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text('AI prompt for ${widget.who}'),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text("Added to your account's AI instructions when the AI decides about messages here."),
        const SizedBox(height: 12),
        TextField(
          key: HomeScreen.promptKey,
          controller: _text,
          autofocus: true,
          minLines: 3,
          maxLines: 8,
          maxLength: 4000,
          decoration: const InputDecoration(
            border: OutlineInputBorder(),
            hintText: 'e.g. Always show questions to me. Hide forwarded videos.',
          ),
        ),
      ],
    ),
    actions: [
      if (widget.current != null) TextButton(onPressed: () => Navigator.pop(context, ''), child: const Text('Remove')),
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      FilledButton(onPressed: () => Navigator.pop(context, _text.text), child: const Text('Save')),
    ],
  );
}

/// Default / Allow / AI / Block for one sender or chat.
class PolicyPicker extends StatelessWidget {
  const PolicyPicker({super.key, required this.current, required this.defaultName, required this.onChanged});

  final Policy? current;
  final String defaultName;

  /// Null: shown, but can't be changed.
  final ValueChanged<Policy?>? onChanged;

  @override
  Widget build(BuildContext context) => SegmentedButton<int>(
    showSelectedIcon: false,
    segments: [
      ButtonSegment(value: -1, label: Text('Default', semanticsLabel: 'Default ($defaultName)')),
      const ButtonSegment(value: 0, label: Text('Allow')),
      const ButtonSegment(value: 1, label: Text('AI')),
      const ButtonSegment(value: 2, label: Text('Block')),
    ],
    selected: {current == null ? -1 : current!.index},
    onSelectionChanged: onChanged == null
        ? null
        : (sel) {
            final v = sel.single;
            onChanged!(v < 0 ? null : Policy.values[v]);
          },
  );
}

class _SettingsTab extends StatefulWidget {
  const _SettingsTab({required this.controller, required this.onSignOut, this.onViewAccount, this.onBackToOwn});

  final InboxController controller;
  final VoidCallback onSignOut;
  final void Function(AuthSession)? onViewAccount;
  final VoidCallback? onBackToOwn;

  @override
  State<_SettingsTab> createState() => _SettingsTabState();
}

class _SettingsTabState extends State<_SettingsTab> {
  late final _instructions = TextEditingController(text: widget.controller.settings?.aiInstructions ?? '');
  late Policy _default = widget.controller.settings?.defaultPolicy ?? Policy.ai;
  late int _context = widget.controller.settings?.aiContext ?? 3;

  @override
  void dispose() {
    _instructions.dispose();
    super.dispose();
  }

  Future<void> _forwarderToken(BuildContext context) async {
    final token = await widget.controller.newForwarderToken();
    if (token == null || !context.mounted) return;
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Forwarder token'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text('Send it as "Authorization: Bearer <token>". It is shown only once.'),
            const SizedBox(height: 12),
            SelectableText(token, style: const TextStyle(fontFamily: 'monospace')),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Clipboard.setData(ClipboardData(text: token)),
            child: const Text('Copy'),
          ),
          FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Close')),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final account = c.account;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        if (account != null)
          ListTile(
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.account_circle, size: 40),
            title: Text(_name(account)),
            subtitle: Text(
              account.readOnly
                  ? 'Viewed read-only by the super account'
                  : account.google
                  ? 'Signed in with Google'
                  : 'Signed in with email',
            ),
          ),
        if (account != null && account.admin && !account.readOnly)
          ListTile(
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.admin_panel_settings),
            title: const Text('All accounts'),
            subtitle: const Text('Open any account read-only'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute<void>(
                builder: (_) => AllAccountsScreen(api: c.api, onOpen: (s) => widget.onViewAccount?.call(s)),
              ),
            ),
          ),
        const SizedBox(height: 8),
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
          onChanged: c.readOnly ? null : (p) => setState(() => _default = p ?? _default),
        ),
        const SizedBox(height: 24),
        Text('AI filter instructions', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        TextField(
          key: HomeScreen.instructionsKey,
          controller: _instructions,
          readOnly: c.readOnly,
          minLines: 3,
          maxLines: 8,
          decoration: const InputDecoration(
            border: OutlineInputBorder(),
            hintText: 'e.g. Show anything that needs my reply or action today. Hide promotions and group chatter.',
          ),
        ),
        const SizedBox(height: 24),
        Text('Earlier messages the AI sees', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 4),
        Text(
          'The latest messages of the same chat help the AI understand a short reply like "OK, 7 works".',
          style: Theme.of(context).textTheme.bodySmall,
        ),
        const SizedBox(height: 8),
        DropdownButtonFormField<int>(
          key: HomeScreen.contextKey,
          initialValue: _context,
          decoration: const InputDecoration(border: OutlineInputBorder()),
          items: [
            for (final n in ({0, 1, 3, 5, 10, _context}.toList()..sort()))
              DropdownMenuItem(
                value: n,
                child: Text(switch (n) {
                  0 => 'None: only the new message',
                  1 => 'Last message',
                  _ => 'Last $n messages',
                }),
              ),
          ],
          onChanged: c.readOnly ? null : (n) => setState(() => _context = n ?? _context),
        ),
        if (!c.readOnly) ...[
          const SizedBox(height: 16),
          FilledButton(
            onPressed: () async {
              await c.saveSettings(
                Settings(defaultPolicy: _default, aiInstructions: _instructions.text.trim(), aiContext: _context),
              );
              if (context.mounted && c.error == null) {
                ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Saved')));
              }
            },
            child: const Text('Save'),
          ),
          const Divider(height: 48),
          if (c.push.supported)
            ListenableBuilder(
              listenable: c,
              builder: (context, _) => ListTile(
                key: HomeScreen.pushKey,
                contentPadding: EdgeInsets.zero,
                leading: Icon(c.pushStatus == PushStatus.on ? Icons.notifications_active : Icons.notifications_off),
                title: const Text('Push notifications'),
                subtitle: Text(c.pushStatus.label),
                trailing: c.pushStatus == PushStatus.blocked || c.pushStatus == PushStatus.failed
                    ? TextButton(onPressed: c.setUpPush, child: const Text('Try again'))
                    : null,
              ),
            ),
          if (c.notifier.supported)
            ListTile(
              key: HomeScreen.notificationsKey,
              contentPadding: EdgeInsets.zero,
              leading: Icon(c.notifier.enabled ? Icons.notifications_active : Icons.notifications_off),
              title: const Text('Notifications in this browser'),
              subtitle: Text(
                c.notifier.enabled
                    ? 'On while Sieve is open. Each chat sets what notifies (chat → ⚙).'
                    : 'Off. Turn on to hear about urgent messages and summaries.',
              ),
              trailing: c.notifier.enabled
                  ? null
                  : TextButton(
                      onPressed: () async {
                        await c.notifier.enable();
                        if (mounted) setState(() {});
                      },
                      child: const Text('Turn on'),
                    ),
            ),
          ListTile(
            key: HomeScreen.forwarderKey,
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.key),
            title: const Text('New forwarder token'),
            subtitle: const Text(
              'Lets another app send messages to Sieve (POST /v1/ingest). '
              'Creating a new token stops the previous one.',
            ),
            onTap: () => _forwarderToken(context),
          ),
        ],
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(account?.readOnly ?? false ? Icons.arrow_back : Icons.logout),
          title: Text(account?.readOnly ?? false ? 'Back to my account' : 'Sign out'),
          onTap: account?.readOnly ?? false ? widget.onBackToOwn : widget.onSignOut,
        ),
      ],
    );
  }
}

String _name(Account a) => a.email ?? a.name ?? 'Account ${a.id}';

/// The super account's list of every account; tapping one opens it read-only.
class AllAccountsScreen extends StatefulWidget {
  const AllAccountsScreen({super.key, required this.api, required this.onOpen});

  final SieveApi api;
  final void Function(AuthSession) onOpen;

  @override
  State<AllAccountsScreen> createState() => _AllAccountsScreenState();
}

class _AllAccountsScreenState extends State<AllAccountsScreen> {
  late final Future<List<Account>> _accounts = widget.api.adminAccounts();
  String? _error;

  Future<void> _open(Account a) async {
    try {
      final session = await widget.api.viewAccount(a.id);
      if (!mounted) return;
      Navigator.pop(context);
      widget.onOpen(session);
    } on ApiException catch (e) {
      setState(() => _error = e.message);
    } catch (e) {
      setState(() => _error = 'Could not reach the server ($e)');
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('All accounts')),
      body: FutureBuilder<List<Account>>(
        future: _accounts,
        builder: (context, snap) {
          if (snap.hasError) return Center(child: Text('Could not load accounts (${snap.error})'));
          if (!snap.hasData) return const Center(child: CircularProgressIndicator());
          return ListView(
            children: [
              if (_error != null)
                Material(
                  color: Theme.of(context).colorScheme.errorContainer,
                  child: ListTile(dense: true, title: Text(_error!)),
                ),
              for (final a in snap.data!)
                ListTile(
                  leading: Icon(a.admin ? Icons.admin_panel_settings : Icons.account_circle),
                  title: Text(_name(a)),
                  subtitle: Text(
                    [
                      if (a.name != null && a.email != null) a.name!,
                      if (a.google) 'Google',
                      if (a.hasPassword) 'password',
                      if (a.admin) 'super account',
                    ].join(' · '),
                  ),
                  trailing: const Icon(Icons.visibility),
                  onTap: () => _open(a),
                ),
            ],
          );
        },
      ),
    );
  }
}
