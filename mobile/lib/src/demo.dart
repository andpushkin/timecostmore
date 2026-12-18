import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

class _Contact {
  const _Contact(this.network, this.id, this.name, this.chatId, this.chatName);
  final String network;
  final String id;
  final String name;
  final String chatId;
  final String chatName;
}

class _Sample {
  const _Sample(this.contact, this.text, {this.show = true, this.reason});
  final _Contact contact;
  final String text;
  final bool show;
  final String? reason;
}

const _mom = _Contact('whatsapp', '@whatsapp_491701:demo', 'Mom', '!family:demo', 'Family');
const _uncle = _Contact('whatsapp', '@whatsapp_491702:demo', 'Uncle Bob', '!family:demo', 'Family');
const _alex = _Contact('whatsapp', '@whatsapp_491703:demo', 'Alex (work)', '!alex:demo', 'Alex (work)');
const _pizza = _Contact('whatsapp', '@whatsapp_491704:demo', 'Pizza Napoli', '!pizza:demo', 'Pizza Napoli');
const _kate = _Contact('telegram', '@telegram_1001:demo', 'Kate', '!kate:demo', 'Kate');
const _dhl = _Contact('telegram', '@telegram_1002:demo', 'DHL Bot', '!dhl:demo', 'DHL Bot');
const _crypto = _Contact('telegram', '@telegram_1003:demo', 'Crypto Signals VIP', '!crypto:demo', 'Crypto Signals VIP');
const _sam = _Contact('signal', '@signal_77:demo', 'Sam', '!sam:demo', 'Sam');

const _history = <_Sample>[
  _Sample(_crypto, '🚀 100x GEM incoming, join VIP now', show: false, reason: 'spam / investment scam'),
  _Sample(_uncle, 'Haha look at this meme 😂', show: false, reason: 'group chatter, no action needed'),
  _Sample(_alex, 'Can you review the Q3 deck before 3pm?', reason: 'work request with deadline'),
  _Sample(_pizza, '2 for 1 on all pizzas this weekend!', show: false, reason: 'advertising'),
  _Sample(_dhl, 'Your parcel arrives today between 14:00 and 16:00', reason: 'time-sensitive delivery'),
  _Sample(_kate, 'Are we still on for dinner on Friday?', reason: 'personal question'),
  _Sample(_mom, 'Call me when you are free ❤️', reason: 'family, asks for a call'),
  _Sample(_sam, 'Sent you the photos from the trip', reason: 'personal'),
];

const _live = <_Sample>[
  _Sample(_alex, 'Meeting moved to 4pm, ok?', reason: 'work, needs reply'),
  _Sample(_pizza, 'Last chance: free dessert with every order', show: false, reason: 'advertising'),
  _Sample(_mom, 'Did you get home safe?', reason: 'family question'),
  _Sample(_crypto, 'Only 3 VIP spots left!!!', show: false, reason: 'spam'),
  _Sample(_dhl, 'Your parcel was delivered to the front door', reason: 'delivery update'),
  _Sample(_uncle, 'Good morning everyone ☀️', show: false, reason: 'group chatter'),
  _Sample(_kate, 'Running 10 min late, sorry!', reason: 'time-sensitive personal'),
  _Sample(_sam, 'Your login code is 482913', reason: 'one-time code'),
];

const _contacts = [_mom, _uncle, _alex, _pizza, _kate, _dhl, _crypto, _sam];

/// In-app stand-in for the sieve backend, so the app can be tried without a server.
/// Applies the same allow / ai / block rules as the real backend to simulated live messages.
class DemoBackend {
  DemoBackend({this.liveInterval = const Duration(seconds: 12), int? seed}) : _rng = Random(seed) {
    final now = DateTime.now().millisecondsSinceEpoch;
    for (var i = 0; i < _history.length; i++) {
      final s = _history[i];
      _store(s, sentAt: now - (_history.length - i) * 17 * 60 * 1000, policy: 'ai', show: s.show);
    }
  }

  static const url = 'https://demo.sieve.local';

  final Duration liveInterval;
  final Random _rng;
  int _nextId = 1;
  final _messages = <Map<String, dynamic>>[];
  final _rules = <Map<String, dynamic>>[];
  final _blocked = <String, int>{};
  Map<String, dynamic> _settings = {
    'default_policy': 'ai',
    'ai_instructions': 'Show anything that needs my reply or action today. Hide ads and group chatter.',
  };
  final _timers = <Timer>[];

  Map<String, dynamic> _store(_Sample s, {required int sentAt, required String policy, required bool show}) {
    final c = s.contact;
    final m = <String, dynamic>{
      'id': _nextId++,
      'network': c.network,
      'external_id': 'demo-$_nextId',
      'chat_id': c.chatId,
      'chat_name': c.chatName,
      'sender_id': c.id,
      'sender_name': c.name,
      'text': s.text,
      'sent_at': sentAt,
      'verdict': show ? 'shown' : 'hidden',
      'policy': policy,
      'ai_status': policy == 'ai' ? 'ok' : 'none',
      'ai_reason': policy == 'ai' ? s.reason : null,
      'received_at': sentAt,
    };
    _messages.add(m);
    return m;
  }

  String? _rule(String scope, String network, String key) {
    for (final r in _rules) {
      if (r['scope'] == scope && r['network'] == network && r['key'] == key) return r['policy'] as String;
    }
    return null;
  }

  /// Simulates one incoming message; returns it if it was shown, null if hidden or blocked.
  Map<String, dynamic>? _arrive() {
    final s = _live[_rng.nextInt(_live.length)];
    final c = s.contact;
    final policy = _rule('sender', c.network, c.id) ??
        _rule('chat', c.network, c.chatId) ??
        _settings['default_policy'] as String;
    if (policy == 'block') {
      _blocked.update(c.id, (n) => n + 1, ifAbsent: () => 1);
      return null;
    }
    final show = policy == 'allow' || s.show;
    final m = _store(s, sentAt: DateTime.now().millisecondsSinceEpoch, policy: policy, show: show);
    return show ? m : null;
  }

  List<Map<String, dynamic>> _senders() => [
        for (final c in _contacts)
          {
            'network': c.network,
            'sender_id': c.id,
            'display_name': c.name,
            'last_seen': _messages.where((m) => m['sender_id'] == c.id).fold<int>(0, (a, m) => max(a, m['sent_at'] as int)),
            'message_count': _messages.where((m) => m['sender_id'] == c.id).length,
            'blocked_count': _blocked[c.id] ?? 0,
          }
      ]..sort((a, b) => (b['last_seen'] as int).compareTo(a['last_seen'] as int));

  late final MockClient client = MockClient.streaming((req, body) async {
    final text = await body.bytesToString();
    final path = req.url.path;
    final q = req.url.queryParameters;
    switch ('${req.method} $path') {
      case 'GET /v1/messages':
        final verdict = q['view'] == 'hidden' ? 'hidden' : 'shown';
        final before = int.tryParse(q['before'] ?? '');
        final limit = int.tryParse(q['limit'] ?? '') ?? 50;
        final list = _messages
            .where((m) => m['verdict'] == verdict && (before == null || (m['id'] as int) < before))
            .toList()
            .reversed
            .take(limit)
            .toList();
        return _json(200, list);
      case 'GET /v1/senders':
        return _json(200, _senders());
      case 'GET /v1/rules':
        return _json(200, _rules);
      case 'PUT /v1/rules':
        final r = jsonDecode(text) as Map<String, dynamic>;
        _rules.removeWhere((x) => x['scope'] == r['scope'] && x['network'] == r['network'] && x['key'] == r['key']);
        _rules.add(r);
        return _empty(204);
      case 'DELETE /v1/rules':
        final k = jsonDecode(text) as Map<String, dynamic>;
        final n = _rules.length;
        _rules.removeWhere((x) => x['scope'] == k['scope'] && x['network'] == k['network'] && x['key'] == k['key']);
        return _empty(_rules.length < n ? 204 : 404);
      case 'GET /v1/settings':
        return _json(200, _settings);
      case 'PUT /v1/settings':
        _settings = jsonDecode(text) as Map<String, dynamic>;
        return _empty(204);
      case 'GET /v1/stream':
        return http.StreamedResponse(_sse(), 200, headers: {'content-type': 'text/event-stream'});
    }
    final show = RegExp(r'^/v1/messages/(\d+)/show$').firstMatch(path);
    if (req.method == 'POST' && show != null) {
      final id = int.parse(show.group(1)!);
      final i = _messages.indexWhere((m) => m['id'] == id);
      if (i < 0) return _empty(404);
      _messages[i]['verdict'] = 'shown';
      return _json(200, _messages[i]);
    }
    return _empty(404);
  });

  Stream<List<int>> _sse() {
    late final StreamController<List<int>> out;
    Timer? timer;
    out = StreamController<List<int>>(
      onListen: () {
        timer = Timer.periodic(liveInterval, (_) {
          final m = _arrive();
          out.add(utf8.encode(m == null ? ': ping\n\n' : 'event: message\ndata: ${jsonEncode(m)}\n\n'));
        });
        _timers.add(timer!);
      },
      onCancel: () => timer?.cancel(),
    );
    return out.stream;
  }

  static http.StreamedResponse _json(int status, Object body) => http.StreamedResponse(
      Stream.value(utf8.encode(jsonEncode(body))), status,
      headers: {'content-type': 'application/json'});

  static http.StreamedResponse _empty(int status) => http.StreamedResponse(const Stream.empty(), status);

  void dispose() {
    for (final t in _timers) {
      t.cancel();
    }
  }
}
