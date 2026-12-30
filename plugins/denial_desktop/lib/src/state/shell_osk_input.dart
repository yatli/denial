import 'package:denial_flutter_sdk/platform.dart'
    show DenialShellKeyboardFallback, DenialShellKeyboardInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'shell_navigation.dart' show BroadcastSignal;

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
  final _inputs = BroadcastSignal<ShellOskInput>();

  Stream<ShellOskInput> get inputs => _inputs.stream;

  void send(
    DenialShellKeyboardInput input, {
    DenialShellKeyboardFallback? fallback,
  }) => _inputs.add(ShellOskInput(input, fallback: fallback));

  void dispose() => _inputs.dispose();
}

final shellOskInputProvider = Provider<ShellOskInputController>((ref) {
  final controller = ShellOskInputController();
  ref.onDispose(controller.dispose);
  return controller;
});
