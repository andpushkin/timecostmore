import 'package:flutter/services.dart';
import 'package:flutter_web_auth_2/flutter_web_auth_2.dart';
import 'package:http/http.dart' as http;

import 'models.dart';
import 'notifier.dart';

http.Client defaultHttpClient() => http.Client();

/// The backend the phone apps talk to, fixed at build time (`--dart-define=SIEVE_SERVER=…`); people can't change it.
const _server = String.fromEnvironment('SIEVE_SERVER', defaultValue: 'https://timecostmorebackend.andpushkin.com');

String serverUrl() => _server;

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

/// The phone apps get notifications through push from the server (not yet); none from the app itself.
Notifier defaultNotifier() => const NoNotifier();
