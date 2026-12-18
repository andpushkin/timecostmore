import 'package:fetch_client/fetch_client.dart';
import 'package:http/http.dart' as http;
import 'package:web/web.dart' as web;

http.Client defaultHttpClient() => FetchClient(mode: RequestMode.cors);

String? defaultServerUrl() => Uri.base.origin;

/// The server sends the browser back to `{public_url}/?auth_code=…`.
const googleClient = 'web';

/// Leaves the app for Google; the page comes back with `?auth_code=` (see [pendingAuthResult]).
Future<String?> googleSignIn(String startUrl) async {
  web.window.location.assign(startUrl);
  return null;
}

/// The result of a Google sign-in this page load came back from, removed from the address bar.
({String? code, String? error})? pendingAuthResult() {
  final q = Uri.base.queryParameters;
  final code = q['auth_code'];
  final error = q['auth_error'];
  if (code == null && error == null) return null;
  web.window.history.replaceState(null, '', Uri.base.path);
  return (code: code, error: error);
}
