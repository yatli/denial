import 'package:denial_flutter_sdk/platform.dart' show DenialShellKeyboardFallback, DenialShellKeyboardInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'shell_navigation.dart' show BroadcastSignal;
class ShellOskInput {
  const ShellOskInput(this.input, {this.fallback});
  final DenialShellKeyboardInput input;
  final DenialShellKeyboardFallback? fallback;
}
class ShellOskInputController {
  final _inputs = BroadcastSignal<ShellOskInput>();
  Stream<ShellOskInput> get inputs => _inputs.stream;
  void send(DenialShellKeyboardInput input, {DenialShellKeyboardFallback? fallback}) =>
      _inputs.add(ShellOskInput(input, fallback: fallback));
  void dispose() => _inputs.dispose();
}
final shellOskInputProvider = Provider<ShellOskInputController>((ref) {
  final controller = ShellOskInputController();
  ref.onDispose(controller.dispose);
  return controller;
});
