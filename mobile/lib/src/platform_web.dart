import 'package:fetch_client/fetch_client.dart';
import 'package:http/http.dart' as http;
import 'package:web/web.dart' as web;

http.Client defaultHttpClient() => FetchClient(mode: RequestMode.cors);

/// The backend's address, fixed at build time when the web app is hosted apart from it
/// (`flutter build web --dart-define=SIEVE_SERVER=https://api.example.com`); otherwise the page's own origin.
const _server = String.fromEnvironment('SIEVE_SERVER');

String? defaultServerUrl() => _server.isNotEmpty ? _server : Uri.base.origin;

/// The server sends the browser back to `{web_url or public_url}/?auth_code=…`.
const googleClient = 'web';

const _verifierKey = 'sieve.google_verifier';

/// Leaves the app for Google; the page comes back with `?auth_code=` (see [pendingAuthResult]).
/// The verifier survives the round trip in this tab's session storage.
Future<String?> googleSignIn(String startUrl, String verifier) async {
  web.window.sessionStorage.setItem(_verifierKey, verifier);
  web.window.location.assign(startUrl);
  return null;
}

/// The result of a Google sign-in that this tab started, removed from the address bar. A result in the
/// address without a sign-in started here (e.g. a link someone sent) is ignored.
({String? code, String? error, String verifier})? pendingAuthResult() {
  final q = Uri.base.queryParameters;
  final code = q['auth_code'];
  final error = q['auth_error'];
  if (code == null && error == null) return null;
  web.window.history.replaceState(null, '', Uri.base.path);
  final verifier = web.window.sessionStorage.getItem(_verifierKey);
  web.window.sessionStorage.removeItem(_verifierKey);
  if (verifier == null) return null;
  return (code: code, error: error, verifier: verifier);
}
