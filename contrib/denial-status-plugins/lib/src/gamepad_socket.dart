import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'gamepad_state_core.dart';
const int gamepadStatusMaxLineBytes = 16 * 1024;
Duration nextReconnectBackoff(Duration cur, Duration max) {
  final d = cur * 2;
  return d > max ? max : d;
}
String gamepadStatusDeclareLine({String app = 'denial-status-plugins'}) =>
    '${jsonEncode(<String, Object>{'v': 1, 'type': 'declare', 'app': app, 'role': 'status', 'capabilities': <String>[]})}\n';
Stream<GamepadState?> watchGamepadStatus({
  List<String>? socketPaths,
  Duration initialBackoff = const Duration(milliseconds: 500),
  Duration maxBackoff = const Duration(seconds: 5),
}) => _StatusSub(
  socketPaths ?? gamepadSocketPaths(),
  initialBackoff,
  maxBackoff,
).start();
class _StatusSub {
  _StatusSub(this.sockets, this.initial, this.max) : _backoff = initial;
  final List<String> sockets;
  final Duration initial, max;
  late final StreamController<GamepadState?> _ctl;
  Duration _backoff;
  bool _closed = false, _connecting = false, _droppingLong = false;
  Socket? _socket;
  StreamSubscription<Uint8List>? _sub;
  Timer? _timer;
  List<int> _line = <int>[];
  Stream<GamepadState?> start() {
    _ctl = StreamController<GamepadState?>(
      onListen: _trigger,
      onCancel: _cancel,
    );
    return _ctl.stream.distinct();
  }
  void _cancel() {
    _closed = true;
    _timer?.cancel();
    _timer = null;
    _sub?.cancel();
    _sub = null;
    _socket?.destroy();
    _socket = null;
    _line = <int>[];
    _droppingLong = false;
  }
  void _emit(GamepadState? s) {
    if (!_closed && !_ctl.isClosed) _ctl.add(s);
  }
  void _trigger() {
    if (_closed || _socket != null || _connecting) return;
    unawaited(_connect());
  }
  void _retry() {
    if (_closed || _timer != null || _socket != null) return;
    final delay = _backoff;
    _backoff = nextReconnectBackoff(_backoff, max);
    _timer = Timer(delay, () {
      _timer = null;
      _trigger();
    });
  }
  void _drop() {
    final had = _socket != null || _sub != null;
    _sub?.cancel();
    _sub = null;
    _socket?.destroy();
    _socket = null;
    _line = <int>[];
    _droppingLong = false;
    if (_closed || !had) return;
    _emit(null);
    _retry();
  }
  void _onBytes(Uint8List chunk) {
    for (final byte in chunk) {
      if (byte == 0x0a) {
        if (!_droppingLong && _line.isNotEmpty) {
          final bytes = _line;
          _line = <int>[];
          _onLine(utf8.decode(bytes, allowMalformed: true));
          if (_closed || _socket == null) return;
        } else {
          _line = <int>[];
        }
        _droppingLong = false;
        continue;
      }
      if (_droppingLong) continue;
      if (_line.length >= gamepadStatusMaxLineBytes) {
        _line = <int>[];
        _droppingLong = true;
        continue;
      }
      _line.add(byte);
    }
  }
  void _onLine(String line) {
    final t = line.trim();
    if (t.isEmpty) return;
    final update = parseGamepadStatusLine(t);
    if (update != null) {
      _backoff = initial;
      _emit(update.state);
      return;
    }
    final ok = parseGamepadDeclaredLine(t);
    if (ok == true) {
      _backoff = initial;
    } else if (ok == false) {
      _drop();
    }
  }
  Future<void> _connect() async {
    if (_closed || _socket != null || _connecting) return;
    if (sockets.isEmpty) {
      _emit(null);
      return;
    }
    _connecting = true;
    try {
      Socket? opened;
      for (final path in sockets) {
        try {
          final s = await Socket.connect(
            InternetAddress(path, type: InternetAddressType.unix),
            0,
          );
          if (_closed) {
            s.destroy();
            return;
          }
          opened = s;
          break;
        } on Object {
          continue;
        }
      }
      if (_closed) {
        opened?.destroy();
        return;
      }
      if (opened == null) {
        _emit(null);
        _retry();
        return;
      }
      _socket = opened;
      _line = <int>[];
      _droppingLong = false;
      _sub = opened.listen(
        _onBytes,
        onError: (Object _) => _drop(),
        onDone: _drop,
        cancelOnError: true,
      );
      try {
        opened.write(gamepadStatusDeclareLine());
        await opened.flush();
      } on Object {
        _drop();
      }
    } finally {
      _connecting = false;
    }
  }
}
