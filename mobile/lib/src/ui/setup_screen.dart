import 'package:flutter/material.dart';

import '../api.dart';
import '../config_store.dart';

/// First-run screen: where is the server and what is the API token.
class SetupScreen extends StatefulWidget {
  const SetupScreen({super.key, required this.onSave, this.initial, this.onDemo, this.defaultUrl});

  static const urlKey = Key('setup-url');
  static const tokenKey = Key('setup-token');
  static const saveKey = Key('setup-save');
  static const demoKey = Key('setup-demo');

  final void Function(ServerConfig) onSave;
  final ServerConfig? initial;

  /// Starts the app on built-in sample data (no server needed).
  final VoidCallback? onDemo;

  /// Suggested server address when nothing is saved yet (web: the page's origin).
  final String? defaultUrl;

  @override
  State<SetupScreen> createState() => _SetupScreenState();
}

class _SetupScreenState extends State<SetupScreen> {
  final _form = GlobalKey<FormState>();
  late final _url = TextEditingController(text: widget.initial?.url ?? widget.defaultUrl ?? 'https://');
  late final _token = TextEditingController(text: widget.initial?.token);
  bool _obscure = true;

  @override
  void dispose() {
    _url.dispose();
    _token.dispose();
    super.dispose();
  }

  void _save() {
    if (!_form.currentState!.validate()) return;
    widget.onSave(ServerConfig(url: _url.text.trim(), token: _token.text.trim()));
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Connect to Sieve')),
      body: SafeArea(
        child: Form(
          key: _form,
          child: ListView(
            padding: const EdgeInsets.all(24),
            children: [
              const Text('Enter your Sieve server address and the API token (SIEVE_API_TOKEN).'),
              const SizedBox(height: 24),
              TextFormField(
                key: SetupScreen.urlKey,
                controller: _url,
                keyboardType: TextInputType.url,
                autocorrect: false,
                decoration: const InputDecoration(labelText: 'Server URL', border: OutlineInputBorder()),
                validator: (v) => SieveApi.validateBaseUrl(v ?? ''),
              ),
              const SizedBox(height: 16),
              TextFormField(
                key: SetupScreen.tokenKey,
                controller: _token,
                obscureText: _obscure,
                autocorrect: false,
                enableSuggestions: false,
                decoration: InputDecoration(
                  labelText: 'API token',
                  border: const OutlineInputBorder(),
                  suffixIcon: IconButton(
                    icon: Icon(_obscure ? Icons.visibility : Icons.visibility_off),
                    onPressed: () => setState(() => _obscure = !_obscure),
                  ),
                ),
                validator: (v) => (v ?? '').trim().isEmpty ? 'Token is required' : null,
              ),
              const SizedBox(height: 24),
              FilledButton(key: SetupScreen.saveKey, onPressed: _save, child: const Text('Connect')),
              if (widget.onDemo != null) ...[
                const SizedBox(height: 32),
                const Text('No server yet?', textAlign: TextAlign.center),
                TextButton(
                  key: SetupScreen.demoKey,
                  onPressed: widget.onDemo,
                  child: const Text('Try the demo with sample messages'),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
