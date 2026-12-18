import 'package:flutter/material.dart';

import '../api.dart';
import '../config_store.dart';
import '../controller.dart';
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
    _config = c;
    if (c != null) {
      _controller = InboxController(SieveApi(c.url, c.token))..keepLive();
    }
  }

  Future<void> _save(ServerConfig c) async {
    await widget.store.save(c);
    setState(() => _connect(c));
  }

  Future<void> _signOut() async {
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
              ? SetupScreen(onSave: _save, initial: _config)
              : HomeScreen(controller: _controller!, onSignOut: _signOut),
    );
  }
}
