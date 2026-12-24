import 'package:denial_desktop/src/widgets/osk/osk_focus_navigation.dart';
import 'package:test/test.dart';

/// The letter keyboard's real layout: the US QWERTY rows with the same flex
/// weights, side offsets, row gaps and key gaps as `shell_osk_panel.dart`
/// (`_buildLetterRows`, `_OskGeometry.layout`, `_placeRow`).
class _QwertyKeyboard {
  _QwertyKeyboard({
    double width = 1000,
    double keyGap = 6,
    double rowGap = 7,
    double rowHeight = 88,
    double splitGap = 0,
  }) {
    const rows = ['q w e r t y u i o p', 'a s d f g h j k l', 'z x c v b n m'];
    const tallRow = 1.067;
    const columns = 10;
    final rowsKeys = [for (final row in rows) row.split(' ')];

    List<(String, double)> letters(int row) => [
      for (final letter in rowsKeys[row]) (letter, 10.0),
    ];

    final definitions = <List<(String, double)>>[
      letters(0),
      letters(1),
      [('shift', 15.0), ...letters(2), ('backspace', 15.0)],
      [
        ('symbols', 17.0),
        ('comma', 10.0),
        ('space', 46.0),
        ('period', 10.0),
        ('enter', 17.0),
      ],
    ];
    final sideKeys = [
      (columns - rowsKeys[0].length) / 2,
      (columns - rowsKeys[1].length) / 2,
      0.0,
      0.0,
    ];
    final extent = [
      rowHeight * tallRow,
      rowHeight * tallRow,
      rowHeight * tallRow,
      rowHeight,
    ];

    var y =
        1000 -
        rowGap * (definitions.length - 1) -
        extent.fold(0.0, (sum, height) => sum + height);
    for (var row = 0; row < definitions.length; row++) {
      final keys = definitions[row];
      final inset = sideKeys[row] * (width + keyGap) / columns;
      final flex = keys.fold(0.0, (sum, key) => sum + key.$2);
      final unit = (width - 2 * inset - keyGap * (keys.length - 1)) / flex;
      var x = inset;
      for (final (name, weight) in keys) {
        final keyWidth = unit * weight;
        index[name] = frames.length;
        names.add(name);
        // A split board moves its right half across the middle gap.
        final shifted = splitGap != 0 && x + keyWidth / 2 > width / 2 + 0.5;
        frames.add(
          OskFocusRect(shifted ? x + splitGap : x, y, keyWidth, extent[row]),
        );
        x += keyWidth + keyGap;
      }
      y += extent[row] + rowGap;
    }
  }

  final frames = <OskFocusRect>[];
  final names = <String>[];
  final index = <String, int>{};

  double centerX(String name) => frames[index[name]!].centerX;

  String? next(String from, OskFocusDirection direction, {double? anchorX}) {
    final target = oskFocusNeighbour(
      rects: frames,
      from: index[from]!,
      direction: direction,
      anchorX: anchorX,
    );
    return target == null ? null : names[target];
  }
}

void main() {
  group('OSK focus navigation on the real QWERTY layout', () {
    test('vertical moves pick the closest key in the adjacent row', () {
      final keyboard = _QwertyKeyboard();
      // s sits exactly between w and e above; up pairs with w and w down
      // with s, keeping the QWERTY columns stable.
      expect(keyboard.next('s', OskFocusDirection.up), 'w');
      expect(keyboard.next('w', OskFocusDirection.down), 's');
      expect(keyboard.next('d', OskFocusDirection.up), 'e');
      expect(keyboard.next('e', OskFocusDirection.down), 'd');
      expect(keyboard.next('a', OskFocusDirection.up), 'q');
      expect(keyboard.next('q', OskFocusDirection.down), 'a');
      expect(keyboard.next('l', OskFocusDirection.up), 'o');

      // Lower rows use the measured centres: z is under s, x under space.
      expect(keyboard.next('s', OskFocusDirection.down), 'z');
      expect(keyboard.next('z', OskFocusDirection.up), 's');
      expect(keyboard.next('d', OskFocusDirection.down), 'x');
      expect(keyboard.next('x', OskFocusDirection.down), 'space');
      expect(keyboard.next('c', OskFocusDirection.down), 'space');
      expect(keyboard.next('z', OskFocusDirection.down), 'comma');
      expect(keyboard.next('l', OskFocusDirection.down), 'backspace');
    });

    test('horizontal moves stay on the row and wrap at its ends', () {
      final keyboard = _QwertyKeyboard();
      expect(keyboard.next('s', OskFocusDirection.left), 'a');
      expect(keyboard.next('s', OskFocusDirection.right), 'd');
      expect(keyboard.next('a', OskFocusDirection.left), 'l');
      expect(keyboard.next('l', OskFocusDirection.right), 'a');
      expect(keyboard.next('q', OskFocusDirection.left), 'p');
      expect(keyboard.next('p', OskFocusDirection.right), 'q');
    });

    test('vertical wraps go to the opposite end of the column band', () {
      final keyboard = _QwertyKeyboard();
      expect(keyboard.next('q', OskFocusDirection.up), 'symbols');
      expect(keyboard.next('p', OskFocusDirection.up), 'enter');
    });

    test('a split board keeps the same pairings across its gap', () {
      final keyboard = _QwertyKeyboard(splitGap: 220);
      expect(keyboard.next('s', OskFocusDirection.up), 'w');
      expect(keyboard.next('w', OskFocusDirection.down), 's');
      expect(keyboard.next('g', OskFocusDirection.up), 't');
      expect(keyboard.next('g', OskFocusDirection.down), 'v');
      expect(keyboard.next('h', OskFocusDirection.up), 'y');
      expect(keyboard.next('h', OskFocusDirection.down), 'b');
      expect(keyboard.next('a', OskFocusDirection.left), 'l');
      expect(keyboard.next('l', OskFocusDirection.right), 'a');
    });

    test('holding a vertical direction cycles one column and returns', () {
      for (final keyboard in [
        _QwertyKeyboard(),
        _QwertyKeyboard(splitGap: 220),
        _QwertyKeyboard(rowHeight: 70.4),
      ]) {
        List<String> cycle(String start, OskFocusDirection direction) {
          var current = start;
          final anchor = keyboard.centerX(start);
          final seen = <String>[start];
          for (var step = 0; step < 20; step++) {
            final target = keyboard.next(current, direction, anchorX: anchor);
            if (target == null) break;
            current = target;
            seen.add(current);
            if (current == start) break;
          }
          return seen;
        }

        expect(cycle('w', OskFocusDirection.down), [
          'w',
          's',
          'z',
          'symbols',
          'w',
        ]);
        expect(cycle('w', OskFocusDirection.up), [
          'w',
          'symbols',
          'z',
          'a',
          'w',
        ]);
        for (final name in keyboard.names) {
          for (final direction in [
            OskFocusDirection.down,
            OskFocusDirection.up,
          ]) {
            final path = cycle(name, direction);
            expect(path.last, name, reason: '$name $direction: $path');
            expect(
              path.length,
              lessThanOrEqualTo(5),
              reason: '$name $direction: $path',
            );
          }
        }
      }
    });

    test('the mappings follow the OSK height scale', () {
      for (final rowHeight in [70.4, 88.0, 105.6]) {
        final keyboard = _QwertyKeyboard(rowHeight: rowHeight);
        expect(keyboard.next('s', OskFocusDirection.up), 'w');
        expect(keyboard.next('w', OskFocusDirection.down), 's');
        expect(keyboard.next('d', OskFocusDirection.up), 'e');
        expect(keyboard.next('s', OskFocusDirection.down), 'z');
        expect(keyboard.next('x', OskFocusDirection.down), 'space');
        expect(keyboard.next('a', OskFocusDirection.left), 'l');
      }
    });
  });
}
