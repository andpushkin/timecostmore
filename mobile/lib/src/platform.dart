/// What differs between the mobile apps and the web app.
///
/// - [defaultHttpClient]: browsers need a fetch()-based client, because the
///   default XHR client buffers the whole response and the live stream never arrives.
/// - [defaultServerUrl]: on the web, the backend set at build time (`--dart-define=SIEVE_SERVER=…`, when another
///   host serves the page), else the page's own origin (the Sieve backend serving the web app itself).
library;

export 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';
