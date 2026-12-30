/// What a mobile Short Mode (Applications) / AppDrawer action should do.
enum HomeApplicationsAction { goHome, toggleDrawer }

/// The mobile shell navigation surface active for gamepad input reporting.
enum ShellNavigationSurface { none, home, recents }

/// Pure navigation-surface predicate shared by reported `shell.navigation.state`
/// and input routing: none while not mobile-only, locked, quick settings,
/// edge panel/OSK, launching, or dragging; home when settled/transitioning
/// home; recents when the overview is visible.
ShellNavigationSurface shellNavigationSurfaceFor({
  required bool mobilePresentation,
  required bool deskBeside,
  required bool lockLayerVisible,
  required bool quickSettingsEngaged,
  required bool edgePanelVisible,
  required bool overviewVisible,
  required bool primaryWindowNull,
  required bool homeTransitionActive,
  required bool launchTransitionActive,
  required bool gestureIdle,
}) {
  if (!mobilePresentation ||
      deskBeside ||
      lockLayerVisible ||
      quickSettingsEngaged ||
      edgePanelVisible) {
    return ShellNavigationSurface.none;
  }
  if (overviewVisible) return ShellNavigationSurface.recents;
  final home = primaryWindowNull || homeTransitionActive;
  if (home && !launchTransitionActive && gestureIdle) {
    return ShellNavigationSurface.home;
  }
  return ShellNavigationSurface.none;
}

/// Applications/AppDrawer on settled mobile Home toggles the app drawer; from
/// an app, Recents, shade, lock, OSK/edge panel, launch transition or gesture
/// it still goes Home.
HomeApplicationsAction homeApplicationsAction({
  required bool primaryWindowNull,
  required bool homeTransitionActive,
  required bool overviewVisible,
  required bool quickSettingsEngaged,
  required bool lockLayerVisible,
  required bool launchTransitionActive,
  required bool gestureIdle,
  required bool edgePanelVisible,
}) {
  final surface = shellNavigationSurfaceFor(
    mobilePresentation: true,
    deskBeside: false,
    lockLayerVisible: lockLayerVisible,
    quickSettingsEngaged: quickSettingsEngaged,
    edgePanelVisible: edgePanelVisible,
    overviewVisible: overviewVisible,
    primaryWindowNull: primaryWindowNull,
    homeTransitionActive: homeTransitionActive,
    launchTransitionActive: launchTransitionActive,
    gestureIdle: gestureIdle,
  );
  return surface == ShellNavigationSurface.home && !homeTransitionActive
      ? HomeApplicationsAction.toggleDrawer
      : HomeApplicationsAction.goHome;
}

/// What a gamepad Back on mobile Home should do first.
enum HomeBackAction { dismissOverlay, firstPage, stay }

HomeBackAction homeBackAction({
  required bool editing,
  required bool pickerOpen,
  required bool dragActive,
  required bool resizeActive,
  required bool onFirstPage,
}) {
  if (editing || pickerOpen || dragActive || resizeActive) {
    return HomeBackAction.dismissOverlay;
  }
  return onFirstPage ? HomeBackAction.stay : HomeBackAction.firstPage;
}

/// Steps [current] by [delta] through [length] entries with wrap-around.
int wrapNavigationStep(int current, int length, int delta) {
  if (length <= 0) return 0;
  return ((current + delta) % length + length) % length;
}

/// Steps through a [columns]-wide grid of [length] entries, wrapping on both
/// axes.
int gridNavigationStep({
  required int current,
  required int length,
  required int columns,
  required int dx,
  required int dy,
}) {
  if (length <= 0) return 0;
  return wrapNavigationStep(current, length, dx + dy * columns);
}
