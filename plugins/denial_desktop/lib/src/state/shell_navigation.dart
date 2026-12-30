import 'dart:async';

import 'package:denial_flutter_sdk/platform.dart'
    show DenialShellNavigationInput;
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'shell_navigation_steps.dart';

/// A synchronous broadcast stream with the same closed-controller guard as
/// the shell's navigation/OSK/drawer request controllers.
class BroadcastSignal<T> {
  final _values = StreamController<T>.broadcast(sync: true);

  Stream<T> get stream => _values.stream;

  void add(T value) {
    if (!_values.isClosed) _values.add(value);
  }

  void dispose() {
    unawaited(_values.close());
  }
}

/// Delivers gamepad and keyboard-driven inputs to the active Home/app drawer
/// or Recents surface.
///
/// The compositor relays them from control clients; [ShellRuntimeBindings]
/// handles Recents itself and forwards Home inputs here, where the Home
/// surface, its app drawer and the grid listen.
class ShellNavigationInputController {
  final _inputs = BroadcastSignal<DenialShellNavigationInput>();

  Stream<DenialShellNavigationInput> get inputs => _inputs.stream;

  void send(DenialShellNavigationInput input) => _inputs.add(input);

  void dispose() => _inputs.dispose();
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
  final _toggles = BroadcastSignal<void>();

  Stream<void> get toggles => _toggles.stream;

  void toggle() => _toggles.add(null);

  void dispose() => _toggles.dispose();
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

  static const _unset = Object();

  ShellNavigationFocus copyWith({
    Object? homeFocusId = _unset,
    Object? drawerFocusId = _unset,
    Object? recentsCardId = _unset,
  }) => ShellNavigationFocus(
    homeFocusId: identical(homeFocusId, _unset)
        ? this.homeFocusId
        : homeFocusId as String?,
    drawerFocusId: identical(drawerFocusId, _unset)
        ? this.drawerFocusId
        : drawerFocusId as String?,
    recentsCardId: identical(recentsCardId, _unset)
        ? this.recentsCardId
        : recentsCardId as int?,
  );
}

class ShellNavigationFocusController extends Notifier<ShellNavigationFocus> {
  @override
  ShellNavigationFocus build() => const ShellNavigationFocus();

  void setHomeFocus(String? id) => state = state.copyWith(homeFocusId: id);

  void setDrawerFocus(String? id) => state = state.copyWith(drawerFocusId: id);

  void setRecentsFocus(int? id) => state = state.copyWith(recentsCardId: id);
}

final shellNavigationFocusProvider =
    NotifierProvider<ShellNavigationFocusController, ShellNavigationFocus>(
      ShellNavigationFocusController.new,
    );
