import 'package:fetch_client/fetch_client.dart';
import 'package:http/http.dart' as http;
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:web/web.dart' as web;

import 'models.dart';
import 'notifier.dart';
import 'push.dart';

http.Client defaultHttpClient() => FetchClient(mode: RequestMode.cors);

/// The backend's address, fixed at build time when the web app is hosted apart from it
/// (`flutter build web --dart-define=SIEVE_SERVER=https://api.example.com`); otherwise the page's own origin.
const _server = String.fromEnvironment('SIEVE_SERVER');

String serverUrl() => _server.isNotEmpty ? _server : Uri.base.origin;

/// The public page (/) offers only Google; /test (linked from nowhere) adds email and password.
bool passwordLogin() => RegExp(r'^/test(/|$)').hasMatch(web.window.location.pathname);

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

/// Opens a video or file in a new tab (or, if the browser blocks that, downloads it as [name]).
Future<bool> openMedia(MediaBytes m, String name) async {
  final blob = web.Blob([m.bytes.toJS].toJS, web.BlobPropertyBag(type: m.type));
  final url = web.URL.createObjectURL(blob);
  if (web.window.open(url, '_blank') == null) {
    final a = web.HTMLAnchorElement()
      ..href = url
      ..download = name;
    a.click();
  }
  return true;
}

/// Browser notifications (shown while the page is open, even in a background tab).
class BrowserNotifier implements Notifier {
  @override
  bool get supported => web.window.has('Notification');

  @override
  bool get enabled => supported && web.Notification.permission == 'granted';

  @override
  Future<bool> enable() async {
    if (!supported) return false;
    final answer = await web.Notification.requestPermission().toDart;
    return answer.toDart == 'granted';
  }

  @override
  void show(String title, String body) {
    if (!enabled) return;
    web.Notification(title, web.NotificationOptions(body: body, icon: 'icons/Icon-192.png'));
  }
}

Notifier defaultNotifier() => BrowserNotifier();

/// The web app notifies through the browser while it is open (see [BrowserNotifier]); no push.
PushService defaultPush() => const NoPush();
