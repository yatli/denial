import 'dart:async';
import 'package:denial_status_plugins/src/gamepad_socket.dart';
import 'package:denial_status_plugins/src/gamepad_state_core.dart';
import 'package:denial_status_plugins/src/performance_core.dart';
Future<void> main(List<String> args) async {
  final sockets = args.isNotEmpty ? <String>[args.first] : gamepadSocketPaths();
  final state = await _firstState(sockets);
  print('gamepad(socket ${sockets.join(' | ')}): '
      '${state == null ? 'none' : '${state.mode.name} ${state.latches}'}');
  final sampler = PerformanceSampler();
  for (var i = 0; i < 3; i++) {
    final s = await sampler.sample();
    final w = s.powerWatts, sk = s.skinCelsius;
    final d = s.downBytesPerSecond, u = s.upBytesPerSecond;
    final marks = <String>[
      if (w != null) formatWatts(w),
      if (sk != null) formatTemperature(sk),
      if (d != null && u != null) '↓${formatRate(d)} ↑${formatRate(u)}',
    ];
    print('sample $i: power=${w?.toStringAsFixed(2)}W '
        'incoming=${s.powering} skin=${sk?.toStringAsFixed(1)}C '
        'soc=${s.socCelsius?.toStringAsFixed(1)}C '
        'batt=${s.batteryCelsius?.toStringAsFixed(1)}C '
        'iface=${s.networkInterface} '
        'down=${d?.toStringAsFixed(0)}B/s up=${u?.toStringAsFixed(0)}B/s '
        'marks=[${marks.join(' ')}]');
    if (i < 2) await Future<void>.delayed(const Duration(seconds: 1));
  }
}
Future<GamepadState?> _firstState(List<String> sockets) {
  final done = Completer<GamepadState?>();
  late final StreamSubscription<GamepadState?> sub;
  Timer? timer;
  void finish(GamepadState? s) {
    if (done.isCompleted) return;
    done.complete(s);
    timer?.cancel();
    sub.cancel();
  }
  sub = watchGamepadStatus(socketPaths: sockets).listen(
    (s) {
      if (s != null) finish(s);
    },
    onError: (Object _) {},
    onDone: () => finish(null),
  );
  timer = Timer(const Duration(seconds: 3), () => finish(null));
  return done.future;
}
