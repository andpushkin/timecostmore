import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

import 'models.dart';

/// Groups message JSON (any order) into conversation JSON like GET /v1/conversations: one per chat, ranked like
/// the server ([Conversation.compare]; `views` by "network|chat_id"). With [reads] ("network|chat_id" → last read id) the inbox counts unread messages.
/// `settings` and `digests` (by "network|chat_id"): each chat's settings and latest summary.
List<Map<String, dynamic>> conversationsOf(Iterable<Map<String, dynamic>> messages, Map<String, int>? reads,
    {Map<String, Map<String, dynamic>> settings = const {},
    Map<String, Map<String, dynamic>> digests = const {},
    Map<String, int> views = const {}}) {
  final byChat = <String, List<Map<String, dynamic>>>{};
  for (final m in messages) {
    byChat.putIfAbsent('${m['network']}|${m['chat_id']}', () => []).add(m);
  }
  final out = [
    for (final e in byChat.entries)
      () {
        final ms = e.value..sort((a, b) => (b['id'] as int).compareTo(a['id'] as int));
        final readUpTo = reads?[e.key] ?? 0;
        // Like the server: the preview is the latest message not hidden, if there is one.
        final seen = ms.where((m) => m['verdict'] != 'hidden');
        return <String, dynamic>{
          'network': ms.first['network'],
          'chat_id': ms.first['chat_id'],
          'chat_name': ms.first['chat_name'],
          'last': seen.isEmpty ? ms.first : seen.first,
          'count': ms.length,
          'hidden': ms.length - seen.length,
          'unread': reads == null ? 0 : ms.where((m) => m['verdict'] == 'shown' && (m['id'] as int) > readUpTo).length,
          'group': ms.any((m) => m['chat_name'] != null && m['chat_name'] != m['sender_name'] && m['verdict'] != 'sent'),
          'digest_hours': settings[e.key]?['digest_hours'] ?? 0,
          'notify': settings[e.key]?['notify'] ?? 'all',
          'digest': digests[e.key],
          'views': views[e.key] ?? 0,
          'seen': seen.isNotEmpty,
        };
      }()
  ];
  // Like the server: chats with something visible first, then by views this week and recency.
  final ranked = out.map(Conversation.fromJson).toList()..sort(Conversation.compare);
  String key(Map<String, dynamic> c) => '${c['network']}|${c['chat_id']}';
  final order = {for (final (i, c) in ranked.indexed) '${c.network}|${c.chatId}': i};
  out.sort((a, b) => order[key(a)]!.compareTo(order[key(b)]!));
  for (final c in out) {
    c.remove('seen');
  }
  return out;
}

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
  DemoBackend({this.liveInterval = const Duration(seconds: 12), this.stepDelay = const Duration(seconds: 2), int? seed})
      : _rng = Random(seed) {
    final now = DateTime.now().millisecondsSinceEpoch;
    for (var i = 0; i < _history.length; i++) {
      final s = _history[i];
      _store(s, sentAt: now - (_history.length - i) * 17 * 60 * 1000, policy: 'ai', show: s.show);
    }
  }

  static const url = 'https://demo.sieve.local';

  final Duration liveInterval;

  /// How long a simulated "scan the QR code" / "enter the code on your phone" step takes.
  final Duration stepDelay;
  final Random _rng;

  /// Connected demo accounts per network; Signal starts connected so the inbox has a source.
  final _logins = <String, List<String>>{'whatsapp': [], 'telegram': [], 'signal': ['demo-signal']};
  static const _networkNames = {'whatsapp': 'WhatsApp', 'telegram': 'Telegram', 'signal': 'Signal'};

  /// Login processes in progress: process id → steps still to come (the first is the current one).
  final _processes = <String, List<Map<String, dynamic>>>{};
  int _nextProcess = 1;
  int _nextId = 1;
  final _messages = <Map<String, dynamic>>[];
  final _reads = <String, int>{};
  final _views = <String, int>{};
  final _chatSettings = <String, Map<String, dynamic>>{};
  final _rules = <Map<String, dynamic>>[];
  final _prompts = <Map<String, dynamic>>[];
  final _blocked = <String, int>{};
  Map<String, dynamic> _settings = {
    'default_policy': 'ai',
    'ai_instructions': 'Show anything that needs my reply or action today. Hide ads and group chatter.',
    'ai_context': 3,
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

  List<Map<String, dynamic>> _chats() {
    final seen = <String>{};
    return [
      for (final c in _contacts)
        if (seen.add(c.chatId))
          {
            'network': c.network,
            'chat_id': c.chatId,
            'name': c.chatName,
            'last_seen': _messages.where((m) => m['chat_id'] == c.chatId).fold<int>(0, (a, m) => max(a, m['sent_at'] as int)),
            'message_count': _messages.where((m) => m['chat_id'] == c.chatId && m['verdict'] == 'shown').length,
          }
    ]..sort((a, b) => (b['last_seen'] as int).compareTo(a['last_seen'] as int));
  }

  static Map<String, dynamic> _field(String id, String type, String name, String description) =>
      {'id': id, 'type': type, 'name': name, 'description': description};

  static Map<String, dynamic> _input(String stepId, String instructions, Map<String, dynamic> field) =>
      {'type': 'user_input', 'step_id': stepId, 'instructions': instructions, 'user_input': {'fields': [field]}};

  static Map<String, dynamic> _display(String stepId, String type, String data, String instructions) =>
      {'type': 'display_and_wait', 'step_id': stepId, 'instructions': instructions, 'display_and_wait': {'type': type, 'data': data}};

  static Map<String, dynamic> _complete(String network) =>
      {'type': 'complete', 'step_id': '$network.complete', 'complete': {'user_login_id': '$network-demo'}};

  static const _flows = {
    'whatsapp': [
      {'id': 'qr', 'name': 'QR code', 'description': 'Scan a QR code with WhatsApp on your phone'},
      {'id': 'phone', 'name': 'Pairing code', 'description': 'Enter your phone number, then type a code into WhatsApp'},
    ],
    'telegram': [
      {'id': 'phone', 'name': 'Phone number', 'description': 'Sign in with your phone number and a login code'},
      {'id': 'qr', 'name': 'QR code', 'description': 'Scan a QR code with Telegram on your phone'},
    ],
  };

  List<Map<String, dynamic>> _script(String network, String flow) {
    const scanWa = 'Open WhatsApp → Settings → Linked devices → Link a device, and scan this code.';
    const scanTg = 'Open Telegram → Settings → Devices → Link Desktop Device, and scan this code.';
    return switch ((network, flow)) {
      ('whatsapp', 'qr') => [
          _display('wa.qr', 'qr', 'https://wa.me/demo-qr-1', scanWa),
          _display('wa.qr', 'qr', 'https://wa.me/demo-qr-2', scanWa),
          _complete(network),
        ],
      ('whatsapp', 'phone') => [
          _input('wa.phone', 'Enter the phone number of your WhatsApp account.',
              _field('phone_number', 'phone_number', 'Phone number', 'With country code, e.g. +44 7700 900123')),
          _display('wa.code', 'code', 'K7QF-2M9X',
              'In WhatsApp: Settings → Linked devices → Link a device → Link with phone number instead, and enter this code.'),
          _complete(network),
        ],
      ('telegram', 'phone') => [
          _input('fi.mau.telegram.login.phone_number', 'Enter the phone number of your Telegram account.',
              _field('fi.mau.telegram.login.phone_number', 'phone_number', 'Phone number', 'With country code')),
          _input('fi.mau.telegram.login.code', 'Telegram sent you a login code (in the Telegram app or by SMS).',
              _field('fi.mau.telegram.login.code', '2fa_code', 'Login code', '5 digits')),
          _complete(network),
        ],
      ('telegram', 'qr') => [_display('tg.qr', 'qr', 'tg://login?token=demo', scanTg), _complete(network)],
      _ => const [],
    };
  }

  /// Advances process [id]; returns the new current step as the server would.
  Future<http.StreamedResponse> _advance(String network, String id, {required bool wait}) async {
    final steps = _processes[id];
    if (steps == null || steps.length < 2) return _json(404, {'error': 'Login not found'});
    if (wait) await Future<void>.delayed(stepDelay);
    steps.removeAt(0);
    final step = steps.first;
    if (step['type'] == 'complete') {
      _processes.remove(id);
      final logins = _logins[network]!;
      if (!logins.contains('$network-demo')) logins.add('$network-demo');
    }
    return _json(200, {'login_id': id, ...step});
  }

  late final MockClient client = MockClient.streaming((req, body) async {
    final text = await body.bytesToString();
    final path = req.url.path;
    final q = req.url.queryParameters;
    switch ('${req.method} $path') {
      case 'GET /v1/me':
        return _json(200, {'id': 1, 'email': 'demo@sieve.app', 'name': 'Demo', 'has_password': true, 'google': false});
      case 'POST /v1/auth/logout':
        return _empty(204);
      case 'POST /v1/ingest-token':
        return _json(200, {'token': 'demo-forwarder-token-${_rng.nextInt(1 << 30)}'});
      case 'GET /v1/chats':
        return _json(200, _chats());
      case 'GET /v1/networks':
        return _json(200, [
          for (final e in _logins.entries)
            {'network': e.key, 'name': _networkNames[e.key], 'available': true, 'logins': List<String>.of(e.value)}
        ]);
      case 'GET /v1/conversations':
        final view = q['view'];
        return _json(
            200,
            conversationsOf(
                _messages.where((m) => switch (view) { 'hidden' => m['verdict'] == 'hidden', 'all' => true, _ => m['verdict'] != 'hidden' }),
                view == 'hidden' ? null : _reads,
                settings: _chatSettings,
                views: _views));
      case 'GET /v1/digests':
        return _json(200, const []);
      case 'PUT /v1/chat-settings':
        final b = jsonDecode(text) as Map<String, dynamic>;
        _chatSettings['${b['network']}|${b['chat_id']}'] = b;
        return _empty(204);
      case 'POST /v1/conversations/view':
        final b = jsonDecode(text) as Map<String, dynamic>;
        final k = '${b['network']}|${b['chat_id']}';
        _views[k] = (_views[k] ?? 0) + 1;
        return _json(200, {'views': _views[k]});
      case 'POST /v1/conversations/read':
        final b = jsonDecode(text) as Map<String, dynamic>;
        final k = '${b['network']}|${b['chat_id']}';
        _reads[k] = max(_reads[k] ?? 0, b['last_id'] as int);
        return _empty(204);
      case 'GET /v1/messages':
        final verdicts = switch (q['view']) {
          'hidden' => {'hidden'},
          'all' => {'shown', 'sent', 'hidden'},
          _ => {'shown', if (q['chat_id'] != null) 'sent'},
        };
        final before = int.tryParse(q['before'] ?? '');
        final limit = int.tryParse(q['limit'] ?? '') ?? 50;
        final list = _messages
            .where((m) => verdicts.contains(m['verdict']) && (before == null || (m['id'] as int) < before))
            .where((m) => q['chat_id'] == null || (m['chat_id'] == q['chat_id'] && m['network'] == q['network']))
            .toList()
            .reversed
            .take(limit)
            .toList();
        return _json(200, list);
      case 'GET /v1/senders':
        return _json(200, _senders());
      case 'GET /v1/prompts':
        return _json(200, _prompts);
      case 'PUT /v1/prompts':
        final p = jsonDecode(text) as Map<String, dynamic>;
        _prompts.removeWhere((x) => x['scope'] == p['scope'] && x['network'] == p['network'] && x['key'] == p['key']);
        if ((p['instructions'] as String).trim().isNotEmpty) _prompts.add(p);
        return _empty(204);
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
    final net = RegExp(r'^/v1/networks/([^/]+)/(.+)$').firstMatch(path);
    if (net != null) {
      final network = Uri.decodeComponent(net.group(1)!);
      final rest = net.group(2)!.split('/').map(Uri.decodeComponent).toList();
      if (!_logins.containsKey(network)) return _json(404, {'error': 'Unknown network'});
      if (req.method == 'GET' && rest.join('/') == 'flows') return _json(200, {'flows': _flows[network] ?? const []});
      if (req.method == 'POST' && rest.length == 3 && rest[0] == 'login' && rest[1] == 'start') {
        final steps = _script(network, rest[2]);
        if (steps.isEmpty) return _json(400, {'error': 'This sign-in method is not available in the demo'});
        final id = 'demo-${_nextProcess++}';
        _processes[id] = steps;
        return _json(200, {'login_id': id, ...steps.first});
      }
      if (req.method == 'POST' && rest.length == 3 && rest[0] == 'login' && rest[2] == 'cancel') {
        _processes.remove(rest[1]);
        return _json(200, {});
      }
      if (req.method == 'POST' && rest.length == 4 && rest[0] == 'login') {
        final kind = rest[3];
        if (kind == 'cancel') {
          _processes.remove(rest[1]);
          return _json(200, {});
        }
        if (kind == 'user_input') {
          final values = text.isEmpty ? const {} : jsonDecode(text) as Map<String, dynamic>;
          if (values.values.any((v) => '$v'.trim().isEmpty)) return _json(400, {'error': 'Please fill in the field'});
        }
        return _advance(network, rest[1], wait: kind == 'display_and_wait');
      }
      if (req.method == 'DELETE' && rest.length == 2 && rest[0] == 'logins') {
        final removed = _logins[network]!.remove(rest[1]);
        return _empty(removed ? 204 : 404);
      }
      return _empty(404);
    }
    final reply = RegExp(r'^/v1/messages/(\d+)/reply$').firstMatch(path);
    if (req.method == 'POST' && reply != null) {
      final to = _messages.where((m) => m['id'] == int.parse(reply.group(1)!)).firstOrNull;
      if (to == null) return _empty(404);
      final sent = <String, dynamic>{
        ...to,
        'id': _nextId++,
        'external_id': 'demo-sent-$_nextId',
        'sender_id': 'owner',
        'sender_name': 'Owner',
        'text': (jsonDecode(text) as Map<String, dynamic>)['text'],
        'sent_at': DateTime.now().millisecondsSinceEpoch,
        'verdict': 'sent',
        'policy': 'allow',
        'ai_status': 'none',
        'ai_reason': null,
        'received_at': DateTime.now().millisecondsSinceEpoch,
      };
      _messages.add(sent);
      return _json(200, sent);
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
