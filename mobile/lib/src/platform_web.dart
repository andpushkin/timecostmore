import 'package:fetch_client/fetch_client.dart';
import 'package:http/http.dart' as http;

http.Client defaultHttpClient() => FetchClient(mode: RequestMode.cors);

String? defaultServerUrl() => Uri.base.origin;
