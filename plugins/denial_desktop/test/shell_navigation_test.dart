import 'package:denial_desktop/src/state/shell_navigation_steps.dart';
import 'package:denial_desktop/src/widgets/osk/osk_focus_navigation.dart';
import 'package:test/test.dart';

void main() {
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
