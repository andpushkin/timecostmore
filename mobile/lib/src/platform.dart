/// What differs between the mobile apps and the web app.
///
/// - [defaultHttpClient]: browsers need a fetch()-based client, because the
///   default XHR client buffers the whole response and the live stream never arrives.
/// - [defaultServerUrl]: the web app is served by the Sieve backend itself, so the
///   page's own origin is the right server address.
library;

export 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';
