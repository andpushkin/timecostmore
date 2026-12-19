/// Shows notifications for what deserves one (the server decides per chat; see `LiveEvent.notify`).
abstract class Notifier {
  /// This platform can show notifications from the app.
  bool get supported;

  /// The person allowed them.
  bool get enabled;

  /// Asks the person to allow notifications; true when allowed.
  Future<bool> enable();

  void show(String title, String body);
}

/// For platforms without notifications from the app yet (they need push from the server).
class NoNotifier implements Notifier {
  const NoNotifier();

  @override
  bool get supported => false;

  @override
  bool get enabled => false;

  @override
  Future<bool> enable() async => false;

  @override
  void show(String title, String body) {}
}
