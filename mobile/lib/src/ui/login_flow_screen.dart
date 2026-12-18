import 'dart:async';

import 'package:flutter/material.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../api.dart';
import '../models.dart';

/// Connects one chat network (WhatsApp, Telegram, …) by walking the bridge's sign-in steps.
/// Pops `true` once the account is connected.
class LoginFlowScreen extends StatefulWidget {
  const LoginFlowScreen({super.key, required this.api, required this.network});

  final SieveApi api;
  final Network network;

  @override
  State<LoginFlowScreen> createState() => _LoginFlowScreenState();
}

class _LoginFlowScreenState extends State<LoginFlowScreen> {
  final _form = GlobalKey<FormState>();
  List<LoginFlow>? _flows;
  LoginStep? _step;
  final _fields = <String, TextEditingController>{};
  bool _busy = false;
  String? _error;

  /// A rejected answer (e.g. a wrong code): shown on the form, which stays, so the user can try again
  /// without starting over (Telegram would send a new code, and soon ask to wait).
  String? _inputError;

  String get _net => widget.network.network;

  @override
  void initState() {
    super.initState();
    _loadFlows();
  }

  @override
  void dispose() {
    final s = _step;
    if (s != null && s.type != 'complete') {
      // Leaving half-way: tell the bridge to drop the sign-in (best effort).
      unawaited(widget.api.cancelLogin(_net, s.processId).catchError((_) {}));
    }
    _step = null;
    for (final c in _fields.values) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _call(Future<void> Function() action) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await action();
    } on ApiException catch (e) {
      _error = e.message;
    } on TimeoutException {
      _error = 'The server took too long to answer';
    } catch (e) {
      _error = 'Could not reach the server ($e)';
    }
    if (mounted) setState(() => _busy = false);
  }

  Future<void> _loadFlows() => _call(() async {
        final flows = await widget.api.flows(_net);
        if (!mounted) return;
        _flows = flows;
        if (flows.length == 1) await _start(flows.single);
      });

  Future<void> _start(LoginFlow flow) async {
    final step = await widget.api.startLogin(_net, flow.id);
    if (mounted) _show(step);
  }

  void _show(LoginStep step) {
    for (final c in _fields.values) {
      c.dispose();
    }
    _fields
      ..clear()
      ..addEntries(step.fields.map((f) => MapEntry(f.id, TextEditingController(text: f.defaultValue ?? ''))));
    setState(() {
      _step = step;
      _inputError = null;
    });
    if (step.type == 'display_and_wait') _wait(step);
  }

  /// Waits on the server until the code is scanned/entered or replaced by a fresh one.
  Future<void> _wait(LoginStep step) async {
    while (true) {
      await Future<void>.delayed(const Duration(milliseconds: 300));
      if (!mounted || _step != step) return;
      try {
        final next = await widget.api.submitStep(_net, step, 'display_and_wait');
        if (mounted && _step == step) _show(next);
        return;
      } on TimeoutException {
        continue; // nothing happened yet: keep waiting on the same step
      } on ApiException catch (e) {
        if (mounted && _step == step) setState(() => _error = e.message);
        return;
      } catch (e) {
        if (mounted && _step == step) setState(() => _error = 'Could not reach the server ($e)');
        return;
      }
    }
  }

  void _submit(LoginStep step) {
    if (!_form.currentState!.validate()) return;
    final values = {for (final e in _fields.entries) e.key: e.value.text.trim()};
    _answer(step, values);
  }

  Future<void> _answer(LoginStep step, Map<String, String> values) async {
    setState(() {
      _busy = true;
      _inputError = null;
    });
    try {
      final next = await widget.api.submitStep(_net, step, 'user_input', values);
      if (mounted) _show(next);
    } on ApiException catch (e) {
      _inputError = e.message;
    } on TimeoutException {
      _inputError = 'The server took too long to answer; try again';
    } catch (e) {
      _inputError = 'Could not reach the server ($e)';
    }
    if (mounted) setState(() => _busy = false);
  }

  void _restart() {
    final s = _step;
    if (s != null && s.type != 'complete') {
      unawaited(widget.api.cancelLogin(_net, s.processId).catchError((_) {}));
    }
    setState(() {
      _step = null;
      _error = null;
    });
    if (_flows == null || _flows!.length == 1) _loadFlows();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: Text('Connect ${widget.network.name}')),
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 520),
            child: ListView(padding: const EdgeInsets.all(24), children: _body(context)),
          ),
        ),
      ),
    );
  }

  List<Widget> _body(BuildContext context) {
    final theme = Theme.of(context);
    final step = _step;
    final error = _error;
    if (error != null) {
      return [
        Icon(Icons.error_outline, size: 48, color: theme.colorScheme.error),
        const SizedBox(height: 16),
        Text(error, textAlign: TextAlign.center),
        const SizedBox(height: 24),
        FilledButton(onPressed: _busy ? null : _restart, child: const Text('Try again')),
      ];
    }
    if (_busy && step == null) return const [SizedBox(height: 120), Center(child: CircularProgressIndicator())];
    if (step == null) return _chooser(context);
    final instructions = step.instructions.isEmpty
        ? const <Widget>[]
        : [Text(step.instructions, style: theme.textTheme.bodyLarge), const SizedBox(height: 24)];
    switch (step.type) {
      case 'complete':
        return [
          const Icon(Icons.check_circle, size: 64, color: Colors.green),
          const SizedBox(height: 16),
          Text('${widget.network.name} is connected', textAlign: TextAlign.center, style: theme.textTheme.titleLarge),
          const SizedBox(height: 8),
          const Text('New messages will appear in Sieve from now on. Choose what to do with each contact or chat in Contacts.',
              textAlign: TextAlign.center),
          const SizedBox(height: 24),
          FilledButton(onPressed: () => Navigator.of(context).pop(true), child: const Text('Done')),
        ];
      case 'user_input':
        return [
          ...instructions,
          Form(
            key: _form,
            child: Column(children: [
              for (final f in step.fields) ...[_field(f, step), const SizedBox(height: 16)],
            ]),
          ),
          if (_inputError != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Text(_inputError!, style: TextStyle(color: theme.colorScheme.error)),
            ),
          FilledButton(onPressed: _busy ? null : () => _submit(step), child: const Text('Continue')),
          TextButton(onPressed: _busy ? null : _restart, child: const Text('Start over')),
          if (_busy) const Padding(padding: EdgeInsets.only(top: 16), child: Center(child: CircularProgressIndicator())),
        ];
      case 'display_and_wait':
        return [
          ...instructions,
          Center(child: _display(step, theme)),
          const SizedBox(height: 24),
          const LinearProgressIndicator(),
          const SizedBox(height: 8),
          Text('Waiting for your phone…', textAlign: TextAlign.center, style: theme.textTheme.bodySmall),
          const SizedBox(height: 16),
          TextButton(onPressed: _restart, child: const Text('Start over')),
        ];
      default:
        return [
          Text('This sign-in method needs a step the app can’t show (${step.type}). Please choose another method.',
              textAlign: TextAlign.center),
          const SizedBox(height: 24),
          FilledButton(onPressed: _restart, child: const Text('Back')),
        ];
    }
  }

  List<Widget> _chooser(BuildContext context) {
    final flows = _flows ?? const [];
    if (flows.isEmpty) return const [Text('This network offers no way to connect right now.')];
    return [
      Text('How do you want to connect ${widget.network.name}?', style: Theme.of(context).textTheme.titleMedium),
      const SizedBox(height: 12),
      for (final f in flows)
        Card(
          child: ListTile(
            title: Text(f.name),
            subtitle: f.description.isEmpty ? null : Text(f.description),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => _call(() => _start(f)),
          ),
        ),
    ];
  }

  Widget _display(LoginStep step, ThemeData theme) {
    final data = step.displayData ?? '';
    switch (step.displayType) {
      case 'qr':
        return Container(
          color: Colors.white,
          padding: const EdgeInsets.all(12),
          child: QrImageView(data: data, size: 240, backgroundColor: Colors.white),
        );
      case 'code':
      case 'emoji':
        return SelectableText(data,
            textAlign: TextAlign.center,
            style: theme.textTheme.displaySmall?.copyWith(fontFamily: 'monospace', letterSpacing: 4));
      default:
        return const CircularProgressIndicator();
    }
  }

  Widget _field(LoginField f, LoginStep step) {
    final controller = _fields[f.id]!;
    if (f.options.isNotEmpty) {
      return DropdownButtonFormField<String>(
        key: Key('field-${f.id}'),
        initialValue: f.options.contains(controller.text) ? controller.text : null,
        decoration: InputDecoration(labelText: f.name, helperText: f.description.isEmpty ? null : f.description,
            border: const OutlineInputBorder()),
        items: [for (final o in f.options) DropdownMenuItem(value: o, child: Text(o))],
        onChanged: (v) => controller.text = v ?? '',
        validator: (v) => v == null ? 'Choose one' : null,
      );
    }
    return TextFormField(
      key: Key('field-${f.id}'),
      controller: controller,
      obscureText: f.secret,
      autocorrect: false,
      enableSuggestions: !f.secret,
      keyboardType: switch (f.type) {
        'phone_number' => TextInputType.phone,
        'email' => TextInputType.emailAddress,
        '2fa_code' => TextInputType.number,
        'url' || 'domain' => TextInputType.url,
        _ => TextInputType.text,
      },
      decoration: InputDecoration(
        labelText: f.name,
        helperText: f.description.isEmpty ? null : f.description,
        helperMaxLines: 3,
        border: const OutlineInputBorder(),
      ),
      validator: (v) => (v ?? '').trim().isEmpty ? 'Required' : null,
      onFieldSubmitted: step.fields.length == 1 ? (_) => _submit(step) : null,
    );
  }
}
