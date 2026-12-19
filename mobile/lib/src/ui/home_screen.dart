import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../api.dart';
import '../controller.dart';
import '../models.dart';
import 'accounts_screen.dart';
import 'message_tile.dart';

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
  static const promptKey = Key('contact-prompt');
  static const contextKey = Key('ai-context');
  static const replyKey = Key('reply-text');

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
  static const _accountsTab = 3;

  int _tab = 0;

  /// Once the user picks a tab, we stop steering them to Accounts.
  bool _chose = false;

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
          Expanded(child: switch (_tab) {
            0 => _MessageList(controller: c, view: Folder.inbox),
            1 => _MessageList(controller: c, view: Folder.hidden),
            2 => _ContactsTab(controller: c),
            _accountsTab => AccountsView(controller: c),
            _ => _SettingsTab(
                controller: c,
                onSignOut: widget.onSignOut,
                onViewAccount: widget.onViewAccount,
                onBackToOwn: widget.onBackToOwn,
              ),
          }),
        ]),
        bottomNavigationBar: NavigationBar(
          selectedIndex: _tab,
          onDestinationSelected: (i) => setState(() {
            _chose = true;
            _tab = i;
          }),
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
            NavigationDestination(
              icon: Badge(isLabelVisible: c.networks.isNotEmpty && !c.anyConnected, child: const Icon(Icons.link)),
              label: 'Accounts',
            ),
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
                  if (controller.loadingOlder(view)) {
                    return const Padding(
                      padding: EdgeInsets.all(12),
                      child: Center(child: SizedBox.square(dimension: 24, child: CircularProgressIndicator(strokeWidth: 2))),
                    );
                  }
                  if (controller.hasOlder(view)) {
                    return TextButton(onPressed: () => controller.loadMore(view), child: const Text('Load older'));
                  }
                  return Padding(
                    padding: const EdgeInsets.all(16),
                    child: Center(
                      child: Text('No older messages', style: TextStyle(color: Theme.of(context).colorScheme.outline)),
                    ),
                  );
                }
                final m = items[i];
                return MessageTile(
                  message: m,
                  onAlwaysShow: view == Folder.hidden && !controller.readOnly ? () => controller.alwaysShow(m) : null,
                  onReply: m.canReply && !controller.readOnly ? () => _reply(context, controller, m) : null,
                );
              },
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

    Widget card({required Key key, required String title, required String subtitle, required Policy? current,
            required ValueChanged<Policy?>? onChanged, String? prompt, VoidCallback? onEditPrompt}) =>
        Card(
          key: key,
          margin: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(title, style: theme.textTheme.titleMedium),
              Text(subtitle, style: theme.textTheme.bodySmall),
              const SizedBox(height: 8),
              PolicyPicker(current: current, defaultName: defaultName, onChanged: onChanged),
              if (prompt != null)
                InkWell(
                  onTap: onEditPrompt,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      Icon(Icons.auto_awesome, size: 16, color: theme.colorScheme.primary),
                      const SizedBox(width: 8),
                      Expanded(child: Text(prompt, style: theme.textTheme.bodyMedium)),
                      if (onEditPrompt != null) Icon(Icons.edit, size: 16, color: theme.colorScheme.outline),
                    ]),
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
            ]),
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
                  title: chat.label,
                  subtitle: '${chat.network} · ${chat.messageCount} messages',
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
                  title: s.label,
                  subtitle: '${s.network} · ${s.messageCount} messages · ${s.blockedCount} blocked',
                  current: c.policyFor(s),
                  onChanged: c.readOnly ? null : (p) => c.setSenderPolicy(s, p),
                  prompt: c.promptFor(Scope.sender, s.network, s.senderId),
                  onEditPrompt: c.readOnly ? null : () => editPrompt(Scope.sender, s.network, s.senderId, s.label),
                );
              },
            );
    }
    return Column(children: [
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
    ]);
  }
}

/// Asks for one contact's AI prompt. Returns the new text ('' to remove it), or null when cancelled.
Future<String?> _askPrompt(BuildContext context, String who, String? current) =>
    showDialog<String>(context: context, builder: (_) => _PromptDialog(who: who, current: current));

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
        content: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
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
        ]),
        actions: [
          if (widget.current != null) TextButton(onPressed: () => Navigator.pop(context, ''), child: const Text('Remove')),
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, _text.text), child: const Text('Save')),
        ],
      );
}

Future<void> _reply(BuildContext context, InboxController c, StoredMessage m) async {
  final sent = await showDialog<bool>(
    context: context,
    builder: (_) => _ReplyDialog(message: m, send: (text) => c.reply(m, text)),
  );
  if (sent == true && context.mounted) {
    ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Sent')));
  }
}

class _ReplyDialog extends StatefulWidget {
  const _ReplyDialog({required this.message, required this.send});

  final StoredMessage message;

  /// Returns null when sent, otherwise the error to show.
  final Future<String?> Function(String text) send;

  @override
  State<_ReplyDialog> createState() => _ReplyDialogState();
}

class _ReplyDialogState extends State<_ReplyDialog> {
  final _text = TextEditingController();
  bool _sending = false;
  String? _error;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final text = _text.text.trim();
    if (text.isEmpty) return;
    setState(() {
      _sending = true;
      _error = null;
    });
    final error = await widget.send(text);
    if (!mounted) return;
    if (error == null) {
      Navigator.pop(context, true);
    } else {
      setState(() {
        _sending = false;
        _error = error;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final m = widget.message;
    final theme = Theme.of(context);
    return AlertDialog(
      title: Text('Reply to ${m.senderLabel}'),
      content: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(m.text, maxLines: 3, overflow: TextOverflow.ellipsis, style: theme.textTheme.bodySmall),
        const SizedBox(height: 4),
        Text('Sent as you on ${m.network}${m.chatName != null ? ', in ${m.chatName}' : ''}.',
            style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.outline)),
        const SizedBox(height: 12),
        TextField(
          key: HomeScreen.replyKey,
          controller: _text,
          autofocus: true,
          minLines: 1,
          maxLines: 6,
          maxLength: 4000,
          decoration: const InputDecoration(border: OutlineInputBorder(), hintText: 'Your reply'),
        ),
        if (_error != null) Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
      ]),
      actions: [
        TextButton(onPressed: _sending ? null : () => Navigator.pop(context, false), child: const Text('Cancel')),
        FilledButton(onPressed: _sending ? null : _send, child: const Text('Send')),
      ],
    );
  }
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
        content: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          const Text('Send it as "Authorization: Bearer <token>". It is shown only once.'),
          const SizedBox(height: 12),
          SelectableText(token, style: const TextStyle(fontFamily: 'monospace')),
        ]),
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
            subtitle: Text(account.readOnly
                ? 'Viewed read-only by the super account'
                : account.google
                    ? 'Signed in with Google'
                    : 'Signed in with email'),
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
        Text('The latest messages of the same chat help the AI understand a short reply like "OK, 7 works".',
            style: Theme.of(context).textTheme.bodySmall),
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
              await c.saveSettings(Settings(defaultPolicy: _default, aiInstructions: _instructions.text.trim(), aiContext: _context));
              if (context.mounted && c.error == null) {
                ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Saved')));
              }
            },
            child: const Text('Save'),
          ),
          const Divider(height: 48),
          ListTile(
            key: HomeScreen.forwarderKey,
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.key),
            title: const Text('New forwarder token'),
            subtitle: const Text('Lets another app send messages to Sieve (POST /v1/ingest). '
                'Creating a new token stops the previous one.'),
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
          return ListView(children: [
            if (_error != null)
              Material(
                color: Theme.of(context).colorScheme.errorContainer,
                child: ListTile(dense: true, title: Text(_error!)),
              ),
            for (final a in snap.data!)
              ListTile(
                leading: Icon(a.admin ? Icons.admin_panel_settings : Icons.account_circle),
                title: Text(_name(a)),
                subtitle: Text([
                  if (a.name != null && a.email != null) a.name!,
                  if (a.google) 'Google',
                  if (a.hasPassword) 'password',
                  if (a.admin) 'super account',
                ].join(' · ')),
                trailing: const Icon(Icons.visibility),
                onTap: () => _open(a),
              ),
          ]);
        },
      ),
    );
  }
}
