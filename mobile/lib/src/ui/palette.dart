import 'package:flutter/material.dart';

/// Messenger colours (close to WhatsApp's), light and dark.
class Palette {
  const Palette._({
    required this.accent,
    required this.badge,
    required this.panel,
    required this.list,
    required this.selected,
    required this.wallpaper,
    required this.incoming,
    required this.outgoing,
    required this.text,
    required this.muted,
    required this.notice,
    required this.noticeText,
    required this.divider,
  });

  /// Buttons, links, the send button.
  final Color accent;

  /// Unread counts.
  final Color badge;

  /// Headers, the composer bar, the left edge.
  final Color panel;

  /// Behind the chat list.
  final Color list;

  /// The open chat in the list.
  final Color selected;

  /// Behind the messages.
  final Color wallpaper;
  final Color incoming;
  final Color outgoing;
  final Color text;
  final Color muted;

  /// Day chips and rows that stand in for messages (hidden by AI).
  final Color notice;
  final Color noticeText;
  final Color divider;

  static const light = Palette._(
    accent: Color(0xFF008069),
    badge: Color(0xFF25D366),
    panel: Color(0xFFF0F2F5),
    list: Colors.white,
    selected: Color(0xFFF0F2F5),
    wallpaper: Color(0xFFEFEAE2),
    incoming: Colors.white,
    outgoing: Color(0xFFD9FDD3),
    text: Color(0xFF111B21),
    muted: Color(0xFF667781),
    notice: Color(0xFFFFF5C4),
    noticeText: Color(0xFF54656F),
    divider: Color(0xFFE9EDEF),
  );

  static const dark = Palette._(
    accent: Color(0xFF00A884),
    badge: Color(0xFF00A884),
    panel: Color(0xFF202C33),
    list: Color(0xFF111B21),
    selected: Color(0xFF2A3942),
    wallpaper: Color(0xFF0B141A),
    incoming: Color(0xFF202C33),
    outgoing: Color(0xFF005C4B),
    text: Color(0xFFE9EDEF),
    muted: Color(0xFF8696A0),
    notice: Color(0xFF182229),
    noticeText: Color(0xFF8696A0),
    divider: Color(0xFF222D34),
  );

  static Palette of(BuildContext context) => Theme.of(context).brightness == Brightness.dark ? dark : light;

  /// The app's theme in these colours.
  static ThemeData theme(Brightness b) {
    final p = b == Brightness.dark ? dark : light;
    final scheme = ColorScheme.fromSeed(seedColor: p.accent, brightness: b).copyWith(
      primary: p.accent,
      surface: p.list,
      onSurface: p.text,
      onSurfaceVariant: p.muted,
    );
    return ThemeData(
      colorScheme: scheme,
      useMaterial3: true,
      scaffoldBackgroundColor: p.list,
      dividerColor: p.divider,
      appBarTheme: AppBarTheme(
        backgroundColor: p.panel,
        foregroundColor: p.text,
        surfaceTintColor: Colors.transparent,
        scrolledUnderElevation: 0,
      ),
      navigationBarTheme: NavigationBarThemeData(backgroundColor: p.list, indicatorColor: p.accent.withValues(alpha: 0.18)),
      navigationRailTheme: NavigationRailThemeData(backgroundColor: p.panel, indicatorColor: p.accent.withValues(alpha: 0.18)),
      dividerTheme: DividerThemeData(color: p.divider, space: 1, thickness: 1),
    );
  }
}
