import 'package:flutter/material.dart';

import '../api.dart';
import '../config_store.dart';
import '../controller.dart';
import '../demo.dart';
import '../platform.dart';
import 'home_screen.dart';
import 'setup_screen.dart';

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

  @override
  void initState() {
    super.initState();
    widget.store.load().then((c) => setState(() {
          _loading = false;
          _connect(c);
        }));
  }

  void _connect(ServerConfig? c) {
    _controller?.dispose();
    _controller = null;
    _demo?.dispose();
    _demo = null;
    _config = c;
    if (c != null) {
      _controller = InboxController(SieveApi(c.url, c.token))..keepLive();
    }
  }

  Future<void> _save(ServerConfig c) async {
    await widget.store.save(c);
    setState(() => _connect(c));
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
    // Keep the URL as a convenience; the token must be re-entered.
    final previous = _config;
    await widget.store.clear();
    setState(() {
      _connect(null);
      _config = previous == null ? null : ServerConfig(url: previous.url, token: '');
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
              ? SetupScreen(onSave: _save, initial: _config, onDemo: _startDemo, defaultUrl: defaultServerUrl())
              : HomeScreen(controller: _controller!, onSignOut: _signOut, demo: _demo != null),
    );
  }
}
