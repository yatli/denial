import 'package:denial_desktop/src/state/shell_navigation_steps.dart';
import 'package:denial_desktop/src/widgets/osk/osk_focus_navigation.dart';
import 'package:test/test.dart';
ShellNavigationSurface _surface({
  bool mobilePresentation = true,
  bool deskBeside = false,
  bool lockLayerVisible = false,
  bool quickSettingsEngaged = false,
  bool edgePanelVisible = false,
  bool edgePanelDragged = false,
  bool overviewVisible = false,
  bool primaryWindowNull = true,
  bool homeTransitionActive = false,
  bool launchTransitionActive = false,
  bool gestureIdle = true,
}) => shellNavigationSurfaceFor(
  mobilePresentation: mobilePresentation,
  deskBeside: deskBeside,
  lockLayerVisible: lockLayerVisible,
  quickSettingsEngaged: quickSettingsEngaged,
  edgePanelEngaged: edgePanelVisible || edgePanelDragged,
  overviewVisible: overviewVisible,
  primaryWindowNull: primaryWindowNull,
  homeTransitionActive: homeTransitionActive,
  launchTransitionActive: launchTransitionActive,
  gestureIdle: gestureIdle,
);
HomeBackAction _back({
  bool editing = false,
  bool pickerOpen = false,
  bool dragActive = false,
  bool resizeActive = false,
  bool onFirstPage = true,
}) => homeBackAction(
  editing: editing,
  pickerOpen: pickerOpen,
  dragActive: dragActive,
  resizeActive: resizeActive,
  onFirstPage: onFirstPage,
);
void main() {
  group('Short Mode (Applications) on mobile', () {
    test('toggles the drawer only on settled mobile Home', () {
      expect(homeApplicationsAction(surface: _surface(), homeTransitionActive: false), HomeApplicationsAction.toggleDrawer);
      for (final surface in [
        _surface(primaryWindowNull: false),
        _surface(overviewVisible: true),
        _surface(quickSettingsEngaged: true),
        _surface(lockLayerVisible: true),
        _surface(launchTransitionActive: true),
        _surface(gestureIdle: false),
        _surface(edgePanelVisible: true),
      ]) {
        expect(homeApplicationsAction(surface: surface, homeTransitionActive: false), HomeApplicationsAction.goHome);
      }
      expect(homeApplicationsAction(surface: _surface(homeTransitionActive: true), homeTransitionActive: true), HomeApplicationsAction.goHome);
    });
  });
  group('Navigation surface predicate', () {
    test('reports home/recents only while inputs are accepted', () {
      for (final (surface, expected) in [
        (_surface(), ShellNavigationSurface.home),
        (_surface(homeTransitionActive: true), ShellNavigationSurface.home),
        (_surface(overviewVisible: true), ShellNavigationSurface.recents),
        (_surface(overviewVisible: true, edgePanelVisible: true), ShellNavigationSurface.none),
        (_surface(edgePanelDragged: true), ShellNavigationSurface.none),
        (_surface(quickSettingsEngaged: true), ShellNavigationSurface.none),
        (_surface(lockLayerVisible: true), ShellNavigationSurface.none),
        (_surface(launchTransitionActive: true), ShellNavigationSurface.none),
        (_surface(launchTransitionActive: true, overviewVisible: true), ShellNavigationSurface.none),
        (_surface(gestureIdle: false), ShellNavigationSurface.none),
        (_surface(primaryWindowNull: false), ShellNavigationSurface.none),
        (_surface(deskBeside: true), ShellNavigationSurface.none),
        (_surface(mobilePresentation: false), ShellNavigationSurface.none),
      ]) {
        expect(surface, expected);
      }
    });
  });
  group('Home Back', () {
    test('dismisses overlays before returning to page 0', () {
      expect(_back(editing: true, onFirstPage: false), HomeBackAction.dismissOverlay);
      expect(_back(pickerOpen: true, onFirstPage: false), HomeBackAction.dismissOverlay);
      expect(_back(dragActive: true, onFirstPage: false), HomeBackAction.dismissOverlay);
      expect(_back(resizeActive: true, onFirstPage: false), HomeBackAction.dismissOverlay);
      expect(_back(onFirstPage: false), HomeBackAction.firstPage);
      expect(_back(), HomeBackAction.stay);
    });
  });
  group('Recents and app drawer stepping', () {
    test('wraps in both directions and handles an empty list', () {
      expect(wrapNavigationStep(0, 3, -1), 2);
      expect(wrapNavigationStep(2, 3, 1), 0);
      expect(wrapNavigationStep(1, 5, 1), 2);
      expect(wrapNavigationStep(0, 0, 1), 0);
    });
    test('steps through a grid by rows and columns with wrap', () {
      for (final (current, dx, dy, expected) in [
        (3, 1, 0, 4),
        (0, -1, 0, 9),
        (9, 0, 1, 3),
        (1, 0, -1, 7),
      ]) {
        expect(gridNavigationStep(current: current, length: 10, columns: 4, dx: dx, dy: dy), expected);
      }
    });
  });
  group('Home grid focus', () {
    final grid = [
      for (var row = 0; row < 2; row++)
        for (var column = 0; column < 3; column++) OskFocusRect(column * 120.0, row * 120.0, 100, 100),
    ];
    int? step(int from, OskFocusDirection direction) => oskFocusNeighbour(rects: grid, from: from, direction: direction);
    test('moves across rows and wraps columns', () {
      expect(step(0, OskFocusDirection.right), 1);
      expect(step(2, OskFocusDirection.right), 0);
      expect(step(0, OskFocusDirection.left), 2);
      expect(step(1, OskFocusDirection.down), 4);
      expect(step(4, OskFocusDirection.up), 1);
      expect(step(1, OskFocusDirection.up), 4);
      expect(step(4, OskFocusDirection.down), 1);
    });
  });
}
