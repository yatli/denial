import 'dart:async';

import 'package:denial_flutter_sdk/platform.dart'
    show DenialShellKeyboardFallback, DenialShellKeyboardInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// One shell keyboard input, with an optional fallback when the input has no
/// effect in the current OSK state (candidate switching with no candidates).
class ShellOskInput {
  const ShellOskInput(this.input, {this.fallback});

  final DenialShellKeyboardInput input;
  final DenialShellKeyboardFallback? fallback;
}

/// Delivers gamepad and keyboard-driven inputs to the visible shell keyboard.
///
/// The compositor relays them from control clients (a gamepad daemon, or a
/// shortcut); [ShellOskPanel] listens while it is shown and ignores them while
/// hidden.
class ShellOskInputController {
  final _inputs = StreamController<ShellOskInput>.broadcast(sync: true);

  Stream<ShellOskInput> get inputs => _inputs.stream;

  void send(
    DenialShellKeyboardInput input, {
    DenialShellKeyboardFallback? fallback,
  }) {
    if (!_inputs.isClosed) {
      _inputs.add(ShellOskInput(input, fallback: fallback));
    }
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
