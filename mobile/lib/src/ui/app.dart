import 'package:flutter/material.dart';

import '../api.dart';
import '../config_store.dart';
import '../controller.dart';
import '../demo.dart';
import '../models.dart';
import '../platform.dart';
import 'home_screen.dart';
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
    // Web: Google sign-in comes back to this page with a one-time code (or an error) in the address.
    final pending = pendingAuthResult();
    if (pending != null) {
      if (pending.code != null) {
        final url = defaultServerUrl() ?? config?.url;
        final api = url == null ? null : SieveApi(url, '');
        try {
          if (api == null) throw const SignInError('No server to finish signing in with');
          final session = await api.exchangeCode(pending.code!, pending.verifier);
          config = ServerConfig(url: url!, token: session.token);
          await widget.store.save(config);
        } on ApiException catch (e) {
          _signInError = e.message;
        } on SignInError catch (e) {
          _signInError = e.message;
        } catch (e) {
          _signInError = 'Could not reach the server ($e)';
        } finally {
          api?.close();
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
      _controller = InboxController(SieveApi(c.url, c.token))..keepLive();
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

  Future<void> _signOut() async {
    if (_demo != null) {
      setState(() => _connect(null)); // leaving the demo keeps any saved real server config untouched
      _config = await widget.store.load();
      setState(() {});
      return;
    }
    // End the session on the server, forget it here; keep the server URL for the next sign-in.
    final previous = _config;
    await _controller?.signOut();
    await widget.store.clear();
    setState(() {
      _connect(previous == null ? null : ServerConfig(url: previous.url, token: ''));
    });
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
      theme: ThemeData(colorSchemeSeed: Colors.teal, useMaterial3: true),
      darkTheme: ThemeData(colorSchemeSeed: Colors.teal, brightness: Brightness.dark, useMaterial3: true),
      home: _loading
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : _controller == null
              ? SignInScreen(
                  onSignedIn: _save,
                  initialUrl: _config?.url,
                  defaultUrl: defaultServerUrl(),
                  initialError: _signInError,
                  onDemo: _startDemo,
                )
              : HomeScreen(controller: _controller!, onSignOut: _signOut, demo: _demo != null),
    );
  }
}
