import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'gamepad_socket.dart';
import 'gamepad_state_core.dart';
export 'gamepad_socket.dart' show gamepadStatusDeclareLine, watchGamepadStatus;
export 'gamepad_state_core.dart';
final gamepadStateProvider = StreamProvider.autoDispose<GamepadState?>(
  (ref) => watchGamepadStatus(),
);
