import 'package:flutter/material.dart';

import '../controller.dart';
import '../models.dart';
import 'login_flow_screen.dart';

/// The chat apps (WhatsApp, Telegram, …) this Sieve account reads, and connecting new ones.
class AccountsView extends StatelessWidget {
  const AccountsView({super.key, required this.controller});

  final InboxController controller;

  Future<void> _connect(BuildContext context, Network n) async {
    final ok = await Navigator.of(context).push<bool>(
      MaterialPageRoute(builder: (_) => LoginFlowScreen(api: controller.api, network: n)),
    );
    if (ok == true) {
      await controller.refresh();
    } else {
      await controller.loadNetworks();
    }
  }

  Future<void> _disconnect(BuildContext context, Network n, String login) async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Disconnect ${n.name}?'),
        content: Text('Sieve stops reading $login. Messages already in Sieve stay.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Disconnect')),
        ],
      ),
    );
    if (yes == true) await controller.disconnect(n, login);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final networks = controller.networks;
    return RefreshIndicator(
      onRefresh: controller.loadNetworks,
      child: ListView(
        padding: const EdgeInsets.all(12),
        children: [
          Padding(
            padding: const EdgeInsets.all(4),
            child: Text(
              'Connect the chat apps Sieve should read. Only messages that arrive after you connect are filtered.',
              style: theme.textTheme.bodyMedium,
            ),
          ),
          if (controller.networksError != null)
            Card(
              color: theme.colorScheme.errorContainer,
              child: ListTile(
                title: Text(controller.networksError!),
                trailing: IconButton(icon: const Icon(Icons.refresh), onPressed: controller.loadNetworks),
              ),
            )
          else if (networks.isEmpty)
            const Padding(
              padding: EdgeInsets.all(16),
              child: Text('This server has no chat apps set up for connecting. '
                  'Messages can still be sent to it with a forwarder token (Settings).'),
            ),
          for (final n in networks)
            Card(
              key: Key('network-${n.network}'),
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                  ListTile(
                    leading: Icon(n.connected ? Icons.link : Icons.link_off,
                        color: n.connected ? Colors.green : theme.disabledColor),
                    title: Text(n.name),
                    subtitle: Text(!n.available
                        ? 'Unavailable right now'
                        : n.connected
                            ? 'Connected · ${n.logins.join(', ')}'
                            : 'Not connected'),
                    trailing: controller.readOnly
                        ? null
                        : FilledButton.tonal(
                            key: Key('connect-${n.network}'),
                            onPressed: n.available ? () => _connect(context, n) : null,
                            child: Text(n.connected ? 'Add' : 'Connect'),
                          ),
                  ),
                  for (final login in n.logins)
                    ListTile(
                      dense: true,
                      contentPadding: const EdgeInsets.only(left: 72, right: 16),
                      title: Text(login),
                      trailing: controller.readOnly
                          ? null
                          : TextButton(
                              key: Key('disconnect-${n.network}-$login'),
                              onPressed: () => _disconnect(context, n, login),
                              child: const Text('Disconnect'),
                            ),
                    ),
                ]),
              ),
            ),
        ],
      ),
    );
  }
}
