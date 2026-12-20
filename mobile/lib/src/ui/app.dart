import 'package:flutter/material.dart';

import '../api.dart';
import '../config_store.dart';
import '../controller.dart';
import '../demo.dart';
import '../models.dart';
import '../platform.dart';
import '../prefs.dart';
import 'home_screen.dart';
import 'palette.dart';
import 'signin_screen.dart';

class SieveApp extends StatefulWidget {
  const SieveApp({super.key, required this.store});

  final ConfigStore store;

  @override
  State<SieveApp> createState() => _SieveAppState();
}

class _SieveAppState extends State<SieveApp> {
  bool _loading = true;
  ServerConfig? _config;
  InboxController? _controller;
  DemoBackend? _demo;
  String? _signInError;

  @override
  void initState() {
    super.initState();
    _start();
  }

  Future<void> _start() async {
    var config = await widget.store.load();
    // A session from another server (an older build, or before the address was built in) isn't valid here.
    if (config != null && config.url != serverUrl()) {
      await widget.store.clear();
      config = null;
    }
    // Web: Google sign-in comes back to this page with a one-time code (or an error) in the address.
    final pending = pendingAuthResult();
    if (pending != null) {
      if (pending.code != null) {
        final url = serverUrl();
        final api = SieveApi(url, '');
        try {
          final session = await api.exchangeCode(pending.code!, pending.verifier);
          config = ServerConfig(url: url, token: session.token);
          await widget.store.save(config);
        } on ApiException catch (e) {
          _signInError = e.message;
        } on SignInError catch (e) {
          _signInError = e.message;
        } catch (e) {
          _signInError = 'Could not reach the server ($e)';
        } finally {
          api.close();
        }
      } else {
        _signInError = pending.error ?? 'Google sign-in failed';
      }
    }
    if (!mounted) return;
    setState(() {
      _loading = false;
      _connect(config);
    });
  }

  void _connect(ServerConfig? c) {
    _controller?.dispose();
    _controller = null;
    _demo?.dispose();
    _demo = null;
    _config = c;
    if (c != null && c.signedIn) {
      _controller = InboxController(SieveApi(c.url, c.token), prefs: SecurePrefs())..keepLive();
    }
  }

  Future<void> _save(ServerConfig c) async {
    await widget.store.save(c);
    setState(() {
      _signInError = null;
      _connect(c);
    });
  }

  void _startDemo() {
    setState(() {
      _connect(null);
      _demo = DemoBackend();
      _controller = InboxController(SieveApi(DemoBackend.url, 'demo', client: _demo!.client))..keepLive();
    });
  }

  /// Super account opens another account read-only; its own session is kept to come back to.
  Future<void> _view(AuthSession view) async {
    final own = _config;
    if (own == null || !own.signedIn) return;
    final ownToken = own.viewing ? own.ownToken : own.token;
    if (own.viewing) await _controller?.signOut(); // close the previous view first
    await _save(ServerConfig(url: own.url, token: view.token, ownToken: ownToken));
  }

  /// Leave the read-only view: end it on the server and return to the super account.
  Future<void> _backToOwn() async {
    final c = _config;
    if (c == null || !c.viewing) return;
    await _controller?.signOut(); // a view left open expires on its own after 12 hours
    await _save(ServerConfig(url: c.url, token: c.ownToken));
  }

  Future<void> _signOut() async {
    if (_config?.viewing ?? false) return _backToOwn();
    if (_demo != null) {
      setState(() => _connect(null)); // leaving the demo keeps any saved real server config untouched
      _config = await widget.store.load();
      setState(() {});
      return;
    }
    // End the session on the server and forget it here.
    await _controller?.signOut();
    await widget.store.clear();
    setState(() => _connect(null));
  }

  @override
  void dispose() {
    _controller?.dispose();
    _demo?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Sieve',
      theme: Palette.theme(Brightness.light),
      darkTheme: Palette.theme(Brightness.dark),
      home: _loading
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : _controller == null
              ? SignInScreen(
                  server: serverUrl(),
                  onSignedIn: _save,
                  initialError: _signInError,
                  passwordLogin: passwordLogin(),
                  onDemo: _startDemo,
                )
              : HomeScreen(
                  controller: _controller!,
                  onSignOut: _signOut,
                  demo: _demo != null,
                  onViewAccount: _view,
                  onBackToOwn: _backToOwn,
                ),
    );
  }
}
