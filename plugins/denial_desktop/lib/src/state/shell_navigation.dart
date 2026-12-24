import 'dart:async';

import 'package:denial_flutter_sdk/platform.dart'
    show DenialShellNavigationInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'shell_navigation_steps.dart';

/// Delivers gamepad and keyboard-driven inputs to the active Home/app drawer
/// or Recents surface.
///
/// The compositor relays them from control clients; [ShellRuntimeBindings]
/// handles Recents itself and forwards Home inputs here, where the Home
/// surface, its app drawer and the grid listen.
class ShellNavigationInputController {
  final _inputs = StreamController<DenialShellNavigationInput>.broadcast(
    sync: true,
  );

  Stream<DenialShellNavigationInput> get inputs => _inputs.stream;

  void send(DenialShellNavigationInput input) {
    if (!_inputs.isClosed) _inputs.add(input);
  }

  void dispose() {
    unawaited(_inputs.close());
  }
}

final shellNavigationInputProvider = Provider<ShellNavigationInputController>((
  ref,
) {
  final controller = ShellNavigationInputController();
  ref.onDispose(controller.dispose);
  return controller;
});

/// Asks the Home surface to toggle its app drawer (short Mode on Home).
class HomeDrawerRequestController {
  final _toggles = StreamController<void>.broadcast(sync: true);

  Stream<void> get toggles => _toggles.stream;

  void toggle() {
    if (!_toggles.isClosed) _toggles.add(null);
  }

  void dispose() {
    unawaited(_toggles.close());
  }
}

final homeDrawerRequestsProvider = Provider<HomeDrawerRequestController>((ref) {
  final controller = HomeDrawerRequestController();
  ref.onDispose(controller.dispose);
  return controller;
});

/// The highlighted item on each navigation surface: Home grid item id,
/// app-drawer app id, and Recents card id.
class ShellNavigationFocus {
  const ShellNavigationFocus({
    this.homeFocusId,
    this.drawerFocusId,
    this.recentsCardId,
  });

  final String? homeFocusId;
  final String? drawerFocusId;
  final int? recentsCardId;
}

class ShellNavigationFocusController extends Notifier<ShellNavigationFocus> {
  @override
  ShellNavigationFocus build() => const ShellNavigationFocus();

  void setHomeFocus(String? id) => state = ShellNavigationFocus(
    homeFocusId: id,
    drawerFocusId: state.drawerFocusId,
    recentsCardId: state.recentsCardId,
  );

  void setDrawerFocus(String? id) => state = ShellNavigationFocus(
    homeFocusId: state.homeFocusId,
    drawerFocusId: id,
    recentsCardId: state.recentsCardId,
  );

  void setRecentsFocus(int? id) => state = ShellNavigationFocus(
    homeFocusId: state.homeFocusId,
    drawerFocusId: state.drawerFocusId,
    recentsCardId: id,
  );
}

final shellNavigationFocusProvider =
    NotifierProvider<ShellNavigationFocusController, ShellNavigationFocus>(
      ShellNavigationFocusController.new,
    );
