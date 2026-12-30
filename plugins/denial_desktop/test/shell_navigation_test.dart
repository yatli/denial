import 'package:denial_desktop/src/state/shell_navigation_steps.dart';
import 'package:denial_desktop/src/widgets/osk/osk_focus_navigation.dart';
import 'package:test/test.dart';

void main() {
  group('Short Mode (Applications) on mobile', () {
    ShellNavigationSurface surface({
      bool primaryWindowNull = true,
      bool homeTransitionActive = false,
      bool overviewVisible = false,
      bool quickSettingsEngaged = false,
      bool lockLayerVisible = false,
      bool launchTransitionActive = false,
      bool gestureIdle = true,
      bool edgePanelEngaged = false,
    }) => shellNavigationSurfaceFor(
      mobilePresentation: true,
      deskBeside: false,
      lockLayerVisible: lockLayerVisible,
      quickSettingsEngaged: quickSettingsEngaged,
      edgePanelEngaged: edgePanelEngaged,
      overviewVisible: overviewVisible,
      primaryWindowNull: primaryWindowNull,
      homeTransitionActive: homeTransitionActive,
      launchTransitionActive: launchTransitionActive,
      gestureIdle: gestureIdle,
    );

    HomeApplicationsAction action({
      bool primaryWindowNull = true,
      bool homeTransitionActive = false,
      bool overviewVisible = false,
      bool quickSettingsEngaged = false,
      bool lockLayerVisible = false,
      bool launchTransitionActive = false,
      bool gestureIdle = true,
      bool edgePanelEngaged = false,
    }) => homeApplicationsAction(
      surface: surface(
        primaryWindowNull: primaryWindowNull,
        homeTransitionActive: homeTransitionActive,
        overviewVisible: overviewVisible,
        quickSettingsEngaged: quickSettingsEngaged,
        lockLayerVisible: lockLayerVisible,
        launchTransitionActive: launchTransitionActive,
        gestureIdle: gestureIdle,
        edgePanelEngaged: edgePanelEngaged,
      ),
      homeTransitionActive: homeTransitionActive,
    );

    test('toggles the app drawer on settled Home', () {
      expect(action(), HomeApplicationsAction.toggleDrawer);
    });

    test(
      'still goes Home from an app, Recents, the shade, lock or a transition',
      () {
        expect(action(primaryWindowNull: false), HomeApplicationsAction.goHome);
        expect(action(overviewVisible: true), HomeApplicationsAction.goHome);
        expect(
          action(quickSettingsEngaged: true),
          HomeApplicationsAction.goHome,
        );
        expect(action(lockLayerVisible: true), HomeApplicationsAction.goHome);
        expect(
          action(homeTransitionActive: true),
          HomeApplicationsAction.goHome,
        );
        expect(
          action(launchTransitionActive: true),
          HomeApplicationsAction.goHome,
        );
        expect(action(gestureIdle: false), HomeApplicationsAction.goHome);
        expect(action(edgePanelEngaged: true), HomeApplicationsAction.goHome);
      },
    );
  });

  group('Navigation surface predicate', () {
    ShellNavigationSurface surface({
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

    test('reports home/recents only while inputs are accepted', () {
      expect(surface(), ShellNavigationSurface.home);
      expect(surface(homeTransitionActive: true), ShellNavigationSurface.home);
      expect(surface(overviewVisible: true), ShellNavigationSurface.recents);
      expect(
        surface(overviewVisible: true, edgePanelVisible: true),
        ShellNavigationSurface.none,
      );
      expect(surface(edgePanelDragged: true), ShellNavigationSurface.none);
      expect(surface(quickSettingsEngaged: true), ShellNavigationSurface.none);
      expect(surface(lockLayerVisible: true), ShellNavigationSurface.none);
      expect(
        surface(launchTransitionActive: true),
        ShellNavigationSurface.none,
      );
      expect(
        surface(launchTransitionActive: true, overviewVisible: true),
        ShellNavigationSurface.none,
      );
      expect(surface(gestureIdle: false), ShellNavigationSurface.none);
      expect(surface(primaryWindowNull: false), ShellNavigationSurface.none);
      expect(surface(deskBeside: true), ShellNavigationSurface.none);
      expect(surface(mobilePresentation: false), ShellNavigationSurface.none);
    });
  });

  group('Home Back', () {
    test('dismisses overlays before returning to page 0', () {
      expect(
        homeBackAction(
          editing: true,
          pickerOpen: false,
          dragActive: false,
          resizeActive: false,
          onFirstPage: false,
        ),
        HomeBackAction.dismissOverlay,
      );
      expect(
        homeBackAction(
          editing: false,
          pickerOpen: false,
          dragActive: false,
          resizeActive: false,
          onFirstPage: false,
        ),
        HomeBackAction.firstPage,
      );
      expect(
        homeBackAction(
          editing: false,
          pickerOpen: false,
          dragActive: false,
          resizeActive: false,
          onFirstPage: true,
        ),
        HomeBackAction.stay,
      );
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
      // Ten drawer apps, four columns: 0 1 2 3 / 4 5 6 7 / 8 9.
      expect(
        gridNavigationStep(current: 3, length: 10, columns: 4, dx: 1, dy: 0),
        4,
      );
      expect(
        gridNavigationStep(current: 0, length: 10, columns: 4, dx: -1, dy: 0),
        9,
      );
      expect(
        gridNavigationStep(current: 9, length: 10, columns: 4, dx: 0, dy: 1),
        3,
      );
      expect(
        gridNavigationStep(current: 1, length: 10, columns: 4, dx: 0, dy: -1),
        7,
      );
    });
  });

  group('Home grid focus', () {
    final grid = [
      for (var row = 0; row < 2; row++)
        for (var column = 0; column < 3; column++)
          OskFocusRect(column * 120.0, row * 120.0, 100, 100),
    ];

    int? step(int from, OskFocusDirection direction) =>
        oskFocusNeighbour(rects: grid, from: from, direction: direction);

    test('moves across the row and wraps left/right', () {
      expect(step(0, OskFocusDirection.right), 1);
      expect(step(2, OskFocusDirection.right), 0);
      expect(step(0, OskFocusDirection.left), 2);
    });

    test('moves between rows and wraps top/bottom in the same column', () {
      expect(step(1, OskFocusDirection.down), 4);
      expect(step(4, OskFocusDirection.up), 1);
      expect(step(1, OskFocusDirection.up), 4);
      expect(step(4, OskFocusDirection.down), 1);
    });
  });
}
