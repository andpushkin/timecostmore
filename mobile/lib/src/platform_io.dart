import 'dart:io' show Platform;

import 'package:flutter/services.dart';
import 'package:flutter_web_auth_2/flutter_web_auth_2.dart';
import 'package:http/http.dart' as http;

import 'models.dart';
import 'notifier.dart';
import 'push.dart';

http.Client defaultHttpClient() => http.Client();

/// The backend the phone apps talk to, fixed at build time (`--dart-define=SIEVE_SERVER=…`); people can't change it.
const _server = String.fromEnvironment('SIEVE_SERVER', defaultValue: 'https://timecostmorebackend.andpushkin.com');

String serverUrl() => _server;

/// The phone apps keep email and password next to Google (they have no secret address).
bool passwordLogin() => true;

/// The server sends the phone apps back to `app.sieve.inbox://auth?code=…`.
const googleClient = 'app';

/// Opens Google sign-in in a browser tab; returns the one-time code, or null if the user closed it.
/// The verifier stays in memory here: the app is still running when the browser tab returns.
Future<String?> googleSignIn(String startUrl, String verifier) async {
  final String result;
  try {
    result = await FlutterWebAuth2.authenticate(url: startUrl, callbackUrlScheme: 'app.sieve.inbox');
  } on PlatformException catch (e) {
    if (e.code == 'CANCELED') return null;
    rethrow;
  }
  final q = Uri.parse(result).queryParameters;
  final code = q['code'];
  if (code != null) return code;
  throw SignInError(q['error'] ?? 'Google sign-in failed');
}

/// Only the web app comes back from Google through a page load.
({String? code, String? error, String verifier})? pendingAuthResult() => null;

/// Videos and files open only in the web app for now.
Future<bool> openMedia(MediaBytes m, String name) async => false;

/// The phone apps get notifications through push from the server (not yet); none from the app itself.
Notifier defaultNotifier() => const NoNotifier();

/// Android gets pushes through Firebase (native code in MainActivity, channel "sieve/push"); iOS not yet.
PushService defaultPush() => Platform.isAndroid ? const AndroidPush() : const NoPush();

class AndroidPush implements PushService {
  const AndroidPush();

  static const _channel = MethodChannel('sieve/push');

  @override
  bool get supported => true;

  @override
  Future<bool> askPermission() async => await _channel.invokeMethod<bool>('askPermission') ?? false;

  @override
  Future<String> token(PushConfig config) async {
    final t = await _channel.invokeMethod<String>('token', config.toChannelArgs());
    if (t == null || t.isEmpty) throw PlatformException(code: 'token', message: 'Firebase gave no token');
    return t;
  }

  @override
  Future<void> deleteToken() => _channel.invokeMethod<void>('deleteToken');
}
