import 'dart:async';

import 'package:denial_flutter_sdk/platform.dart' show DenialShellKeyboardInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Delivers gamepad and keyboard-driven inputs to the visible shell keyboard.
///
/// The compositor relays them from control clients (a gamepad daemon, or a
/// shortcut); [ShellOskPanel] listens while it is shown and ignores them while
/// hidden.
class ShellOskInputController {
  final _inputs = StreamController<DenialShellKeyboardInput>.broadcast(
    sync: true,
  );

  Stream<DenialShellKeyboardInput> get inputs => _inputs.stream;

  void send(DenialShellKeyboardInput input) {
    if (!_inputs.isClosed) _inputs.add(input);
  }

  void dispose() {
    unawaited(_inputs.close());
  }
}

final shellOskInputProvider = Provider<ShellOskInputController>((ref) {
  final controller = ShellOskInputController();
  ref.onDispose(controller.dispose);
  return controller;
});
