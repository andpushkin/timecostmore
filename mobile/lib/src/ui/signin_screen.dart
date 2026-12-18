import 'package:flutter/material.dart';

import '../api.dart';
import '../auth_challenge.dart';
import '../config_store.dart';
import '../models.dart';
import '../platform.dart' as platform;

/// Server address + sign in (email/password or Google) or create an account.
class SignInScreen extends StatefulWidget {
  const SignInScreen({
    super.key,
    required this.onSignedIn,
    this.apiFor,
    this.googleSignIn,
    this.initialUrl,
    this.defaultUrl,
    this.initialError,
    this.onDemo,
  });

  static const urlKey = Key('signin-url');
  static const emailKey = Key('signin-email');
  static const passwordKey = Key('signin-password');
  static const nameKey = Key('signin-name');
  static const submitKey = Key('signin-submit');
  static const modeKey = Key('signin-mode');
  static const googleKey = Key('signin-google');
  static const demoKey = Key('signin-demo');

  final void Function(ServerConfig) onSignedIn;

  /// Builds the (signed-out) client for a server URL; tests inject a fake backend here.
  final SieveApi Function(String url)? apiFor;

  /// Opens Google sign-in and returns the one-time code (null: cancelled, or the page navigated away on web).
  final Future<String?> Function(String startUrl)? googleSignIn;

  /// The last server used (kept after signing out).
  final String? initialUrl;

  /// Suggested server when none was used before (web: the page's own address).
  final String? defaultUrl;

  /// An error to show right away (e.g. Google sign-in that came back with an error).
  final String? initialError;

  /// Starts the app on built-in sample data (no server needed).
  final VoidCallback? onDemo;

  @override
  State<SignInScreen> createState() => _SignInScreenState();
}

class _SignInScreenState extends State<SignInScreen> {
  final _form = GlobalKey<FormState>();
  late final _url = TextEditingController(text: widget.initialUrl ?? widget.defaultUrl ?? 'https://');
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _name = TextEditingController();
  bool _register = false;
  bool _busy = false;
  bool _obscure = true;
  late String? _error = widget.initialError;

  @override
  void dispose() {
    _url.dispose();
    _email.dispose();
    _password.dispose();
    _name.dispose();
    super.dispose();
  }

  String get _server => _url.text.trim();

  SieveApi _api() => (widget.apiFor ?? (url) => SieveApi(url, ''))(_server);

  Future<void> _run(Future<AuthSession?> Function(SieveApi api) action) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final api = _api();
    try {
      final session = await action(api);
      if (session != null) widget.onSignedIn(ServerConfig(url: _server, token: session.token));
    } on ApiException catch (e) {
      _error = e.message;
    } on SignInError catch (e) {
      _error = e.message;
    } catch (e) {
      _error = 'Could not reach the server ($e)';
    } finally {
      api.close();
      if (mounted) setState(() => _busy = false);
    }
  }

  void _submit() {
    if (!_form.currentState!.validate()) return;
    final email = _email.text.trim();
    final password = _password.text;
    _run((api) => _register ? api.register(email, password, name: _name.text.trim()) : api.login(email, password));
  }

  void _google() {
    final bad = SieveApi.validateBaseUrl(_server);
    if (bad != null) {
      setState(() => _error = bad);
      return;
    }
    _run((api) async {
      final p = await api.providers();
      if (!p.google) throw const SignInError('Google sign-in is not enabled on this server');
      final verifier = newVerifier();
      final start = api.googleStartUrl(platform.googleClient, challengeFor(verifier));
      final code = await (widget.googleSignIn ?? (url) => platform.googleSignIn(url, verifier))(start);
      if (code == null) return null;
      return api.exchangeCode(code, verifier);
    });
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      appBar: AppBar(title: Text(_register ? 'Create your Sieve account' : 'Sign in to Sieve')),
      body: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 480),
            child: Form(
              key: _form,
              child: ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  TextFormField(
                    key: SignInScreen.urlKey,
                    controller: _url,
                    keyboardType: TextInputType.url,
                    autocorrect: false,
                    decoration: const InputDecoration(labelText: 'Server', border: OutlineInputBorder()),
                    validator: (v) => SieveApi.validateBaseUrl(v ?? ''),
                  ),
                  const SizedBox(height: 16),
                  if (_register) ...[
                    TextFormField(
                      key: SignInScreen.nameKey,
                      controller: _name,
                      textCapitalization: TextCapitalization.words,
                      decoration: const InputDecoration(labelText: 'Your name (optional)', border: OutlineInputBorder()),
                    ),
                    const SizedBox(height: 16),
                  ],
                  TextFormField(
                    key: SignInScreen.emailKey,
                    controller: _email,
                    keyboardType: TextInputType.emailAddress,
                    autocorrect: false,
                    autofillHints: const [AutofillHints.email],
                    decoration: const InputDecoration(labelText: 'Email', border: OutlineInputBorder()),
                    validator: (v) => (v ?? '').trim().contains('@') ? null : 'Enter your email address',
                  ),
                  const SizedBox(height: 16),
                  TextFormField(
                    key: SignInScreen.passwordKey,
                    controller: _password,
                    obscureText: _obscure,
                    autocorrect: false,
                    enableSuggestions: false,
                    autofillHints: [_register ? AutofillHints.newPassword : AutofillHints.password],
                    decoration: InputDecoration(
                      labelText: 'Password',
                      border: const OutlineInputBorder(),
                      helperText: _register ? 'At least 10 characters' : null,
                      suffixIcon: IconButton(
                        icon: Icon(_obscure ? Icons.visibility : Icons.visibility_off),
                        onPressed: () => setState(() => _obscure = !_obscure),
                      ),
                    ),
                    validator: (v) {
                      final p = v ?? '';
                      if (p.isEmpty) return 'Enter your password';
                      if (_register && p.length < 10) return 'Use at least 10 characters';
                      return null;
                    },
                    onFieldSubmitted: (_) => _submit(),
                  ),
                  if (_error != null) ...[
                    const SizedBox(height: 16),
                    Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
                  ],
                  const SizedBox(height: 24),
                  FilledButton(
                    key: SignInScreen.submitKey,
                    onPressed: _busy ? null : _submit,
                    child: Text(_register ? 'Create account' : 'Sign in'),
                  ),
                  TextButton(
                    key: SignInScreen.modeKey,
                    onPressed: _busy ? null : () => setState(() {
                      _register = !_register;
                      _error = null;
                    }),
                    child: Text(_register ? 'I already have an account' : 'Create an account'),
                  ),
                  const SizedBox(height: 8),
                  Row(children: [
                    const Expanded(child: Divider()),
                    Padding(padding: const EdgeInsets.symmetric(horizontal: 12), child: Text('or', style: theme.textTheme.bodySmall)),
                    const Expanded(child: Divider()),
                  ]),
                  const SizedBox(height: 8),
                  OutlinedButton.icon(
                    key: SignInScreen.googleKey,
                    onPressed: _busy ? null : _google,
                    icon: const Icon(Icons.account_circle),
                    label: const Text('Continue with Google'),
                  ),
                  if (_busy) const Padding(padding: EdgeInsets.only(top: 16), child: Center(child: CircularProgressIndicator())),
                  if (widget.onDemo != null) ...[
                    const SizedBox(height: 32),
                    Text('No server yet?', textAlign: TextAlign.center, style: theme.textTheme.bodySmall),
                    TextButton(
                      key: SignInScreen.demoKey,
                      onPressed: widget.onDemo,
                      child: const Text('Try the demo with sample messages'),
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
