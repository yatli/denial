enum HomeApplicationsAction { goHome, toggleDrawer }
enum ShellNavigationSurface { none, home, recents }
ShellNavigationSurface shellNavigationSurfaceFor({
  required bool mobilePresentation,
  required bool deskBeside,
  required bool lockLayerVisible,
  required bool quickSettingsEngaged,
  required bool edgePanelEngaged,
  required bool overviewVisible,
  required bool primaryWindowNull,
  required bool homeTransitionActive,
  required bool launchTransitionActive,
  required bool gestureIdle,
}) {
  if (!mobilePresentation || deskBeside || lockLayerVisible || quickSettingsEngaged || edgePanelEngaged) {
    return ShellNavigationSurface.none;
  }
  if (!gestureIdle || launchTransitionActive) return ShellNavigationSurface.none;
  if (overviewVisible) return ShellNavigationSurface.recents;
  return primaryWindowNull || homeTransitionActive ? ShellNavigationSurface.home : ShellNavigationSurface.none;
}
HomeApplicationsAction homeApplicationsAction({required ShellNavigationSurface surface, required bool homeTransitionActive}) =>
    surface == ShellNavigationSurface.home && !homeTransitionActive ? HomeApplicationsAction.toggleDrawer : HomeApplicationsAction.goHome;
enum HomeBackAction { dismissOverlay, firstPage, stay }
HomeBackAction homeBackAction({required bool editing, required bool pickerOpen, required bool dragActive, required bool resizeActive, required bool onFirstPage}) {
  if (editing || pickerOpen || dragActive || resizeActive) return HomeBackAction.dismissOverlay;
  return onFirstPage ? HomeBackAction.stay : HomeBackAction.firstPage;
}
int wrapNavigationStep(int current, int length, int delta) =>
    length <= 0 ? 0 : ((current + delta) % length + length) % length;
int gridNavigationStep({required int current, required int length, required int columns, required int dx, required int dy}) =>
    length <= 0 ? 0 : wrapNavigationStep(current, length, dx + dy * columns);
