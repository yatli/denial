import 'dart:convert';
import 'dart:io';
const String gamepadSocketFileName = 'gamepad.sock';
List<String> gamepadSocketPaths({Map<String, String>? environment}) {
  final runtime = (environment ?? Platform.environment)['XDG_RUNTIME_DIR'];
  if (runtime == null || runtime.isEmpty) return const <String>[];
  final base = runtime.endsWith('/')
      ? runtime.substring(0, runtime.length - 1)
      : runtime;
  return <String>['$base/denial/$gamepadSocketFileName'];
}
enum GamepadMode {
  passthrough,
  mouseKeyboard,
  aware;
  static GamepadMode? parse(String v) => switch (v.trim().toLowerCase()) {
    'passthrough' || 'gamepad' || 'pad' => GamepadMode.passthrough,
    'mk' || 'mouse_keyboard' || 'mouse-keyboard' || 'mousekeyboard' =>
      GamepadMode.mouseKeyboard,
    'aware' => GamepadMode.aware,
    _ => null,
  };
}
const Map<String, String> _latchAliases = <String, String>{
  'ctrl': 'ctrl',
  'control': 'ctrl',
  'alt': 'alt',
  'shift': 'shift',
  'esc': 'esc',
  'escape': 'esc',
  'super': 'super',
  'meta': 'super',
  'win': 'super',
  'cmd': 'super',
  'command': 'super',
  'logo': 'super',
};
class GamepadState {
  const GamepadState({required this.mode, required this.latches});
  final GamepadMode mode;
  final Set<String> latches;
  bool hasLatch(String key) => latches.contains(key);
  @override
  bool operator ==(Object o) =>
      o is GamepadState &&
      o.mode == mode &&
      o.latches.length == latches.length &&
      o.latches.containsAll(latches);
  @override
  int get hashCode => Object.hash(mode, Object.hashAllUnordered(latches));
}
class GamepadStatusUpdate {
  const GamepadStatusUpdate(this.state);
  final GamepadState? state;
}
GamepadState? _parseState(Map<String, dynamic> m) {
  if (m['schema'] != 1) return null;
  final mode = m['mode'] is String
      ? GamepadMode.parse(m['mode'] as String)
      : null;
  if (mode == null) return null;
  final latches = <String>{};
  if (m['latches'] is List) {
    for (final e in m['latches'] as List) {
      if (e is String) {
        final c = _latchAliases[e.trim().toLowerCase()];
        if (c != null) latches.add(c);
      }
    }
  }
  return GamepadState(mode: mode, latches: Set<String>.unmodifiable(latches));
}
GamepadStatusUpdate? parseGamepadStatusLine(String line) {
  try {
    final d = jsonDecode(line);
    if (d is! Map<String, dynamic> || d['type'] != 'state') return null;
    if (d['v'] != 1) return const GamepadStatusUpdate(null);
    final s = d['state'];
    if (s is! Map<String, dynamic> || s['connected'] != true) {
      return const GamepadStatusUpdate(null);
    }
    return GamepadStatusUpdate(_parseState(s));
  } on Object {
    return null;
  }
}
bool? parseGamepadDeclaredLine(String line) {
  try {
    final d = jsonDecode(line);
    if (d is! Map<String, dynamic> ||
        d['type'] != 'declared' ||
        d['v'] != 1) {
      return null;
    }
    return d['ok'] is bool ? d['ok'] as bool : null;
  } on Object {
    return null;
  }
}
