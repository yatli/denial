/// What a mobile Short Mode (Applications) action should do.
enum HomeApplicationsAction { goHome, toggleDrawer }

/// Applications on settled mobile Home toggles the app drawer; from an app,
/// Recents, the shade or the lock screen it still goes Home.
HomeApplicationsAction homeApplicationsAction({
  required bool primaryWindowNull,
  required bool homeTransitionActive,
  required bool overviewVisible,
  required bool quickSettingsEngaged,
  required bool lockLayerVisible,
}) {
  if (primaryWindowNull &&
      !homeTransitionActive &&
      !overviewVisible &&
      !quickSettingsEngaged &&
      !lockLayerVisible) {
    return HomeApplicationsAction.toggleDrawer;
  }
  return HomeApplicationsAction.goHome;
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
