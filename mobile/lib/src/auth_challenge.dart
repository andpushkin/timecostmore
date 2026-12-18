import 'dart:convert';
import 'dart:math';

import 'package:crypto/crypto.dart';

/// A fresh secret for one Google sign-in. Only its hash ([challengeFor]) goes to the server when the sign-in
/// starts; the secret itself is shown only when exchanging the code, so a code that reaches anyone else
/// (a link someone sends you, another app catching the redirect) can't be used.
String newVerifier() {
  final r = Random.secure();
  return base64Url.encode(List<int>.generate(32, (_) => r.nextInt(256))).replaceAll('=', '');
}

/// base64url(SHA-256(verifier)) without padding, as the server checks.
String challengeFor(String verifier) => base64Url.encode(sha256.convert(utf8.encode(verifier)).bytes).replaceAll('=', '');
