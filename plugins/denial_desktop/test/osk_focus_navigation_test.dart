import 'package:denial_desktop/src/widgets/osk/osk_focus_navigation.dart';
import 'package:test/test.dart';
class _QwertyKeyboard {
  _QwertyKeyboard({
    double width = 1000,
    double keyGap = 6,
    double rowGap = 7,
    double rowHeight = 88,
    double splitGap = 0,
  }) {
    const rows = ['q w e r t y u i o p', 'a s d f g h j k l', 'z x c v b n m'];
    final rowsKeys = [for (final row in rows) row.split(' ')];
    List<(String, double)> letters(int row) => [for (final letter in rowsKeys[row]) (letter, 10.0)];
    final definitions = <List<(String, double)>>[
      letters(0),
      letters(1),
      [('shift', 15.0), ...letters(2), ('backspace', 15.0)],
      [('symbols', 17.0), ('comma', 10.0), ('space', 46.0), ('period', 10.0), ('enter', 17.0)],
    ];
    final sideKeys = [(10 - rowsKeys[0].length) / 2, (10 - rowsKeys[1].length) / 2, 0.0, 0.0];
    final extent = [rowHeight * 1.067, rowHeight * 1.067, rowHeight * 1.067, rowHeight];
    var y = 1000 - rowGap * (definitions.length - 1) - extent.fold(0.0, (sum, h) => sum + h);
    for (var row = 0; row < definitions.length; row++) {
      final keys = definitions[row];
      final inset = sideKeys[row] * (width + keyGap) / 10;
      final flex = keys.fold(0.0, (sum, key) => sum + key.$2);
      final unit = (width - 2 * inset - keyGap * (keys.length - 1)) / flex;
      var x = inset;
      for (final (name, weight) in keys) {
        final keyWidth = unit * weight;
        index[name] = frames.length;
        names.add(name);
        final shifted = splitGap != 0 && x + keyWidth / 2 > width / 2 + 0.5;
        frames.add(OskFocusRect(shifted ? x + splitGap : x, y, keyWidth, extent[row]));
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
    final target = oskFocusNeighbour(rects: frames, from: index[from]!, direction: direction, anchorX: anchorX);
    return target == null ? null : names[target];
  }
}
void main() {
  group('OSK focus navigation on the real QWERTY layout', () {
    test('vertical moves pick the closest key in the adjacent row', () {
      final keyboard = _QwertyKeyboard();
      for (final (from, direction, to) in [
        ('s', OskFocusDirection.up, 'w'),
        ('w', OskFocusDirection.down, 's'),
        ('d', OskFocusDirection.up, 'e'),
        ('e', OskFocusDirection.down, 'd'),
        ('a', OskFocusDirection.up, 'q'),
        ('q', OskFocusDirection.down, 'a'),
        ('l', OskFocusDirection.up, 'o'),
        ('s', OskFocusDirection.down, 'z'),
        ('z', OskFocusDirection.up, 's'),
        ('d', OskFocusDirection.down, 'x'),
        ('x', OskFocusDirection.down, 'space'),
        ('c', OskFocusDirection.down, 'space'),
        ('z', OskFocusDirection.down, 'comma'),
        ('l', OskFocusDirection.down, 'backspace'),
      ]) {
        expect(keyboard.next(from, direction), to, reason: '$from $direction');
      }
    });
    test('horizontal moves stay on the row and wrap at its ends', () {
      final keyboard = _QwertyKeyboard();
      for (final (from, direction, to) in [
        ('s', OskFocusDirection.left, 'a'),
        ('s', OskFocusDirection.right, 'd'),
        ('a', OskFocusDirection.left, 'l'),
        ('l', OskFocusDirection.right, 'a'),
        ('q', OskFocusDirection.left, 'p'),
        ('p', OskFocusDirection.right, 'q'),
      ]) {
        expect(keyboard.next(from, direction), to);
      }
    });
    test('vertical wraps and split/height layouts keep pairings', () {
      final keyboard = _QwertyKeyboard();
      expect(keyboard.next('q', OskFocusDirection.up), 'symbols');
      expect(keyboard.next('p', OskFocusDirection.up), 'enter');
      final split = _QwertyKeyboard(splitGap: 220);
      for (final (from, direction, to) in [
        ('s', OskFocusDirection.up, 'w'),
        ('w', OskFocusDirection.down, 's'),
        ('g', OskFocusDirection.up, 't'),
        ('g', OskFocusDirection.down, 'v'),
        ('h', OskFocusDirection.up, 'y'),
        ('h', OskFocusDirection.down, 'b'),
        ('a', OskFocusDirection.left, 'l'),
        ('l', OskFocusDirection.right, 'a'),
      ]) {
        expect(split.next(from, direction), to);
      }
      for (final rowHeight in [70.4, 88.0, 105.6]) {
        final scaled = _QwertyKeyboard(rowHeight: rowHeight);
        expect(scaled.next('s', OskFocusDirection.up), 'w');
        expect(scaled.next('w', OskFocusDirection.down), 's');
        expect(scaled.next('d', OskFocusDirection.up), 'e');
        expect(scaled.next('s', OskFocusDirection.down), 'z');
        expect(scaled.next('x', OskFocusDirection.down), 'space');
        expect(scaled.next('a', OskFocusDirection.left), 'l');
      }
    });
    test('holding a vertical direction cycles one column and returns', () {
      for (final keyboard in [_QwertyKeyboard(), _QwertyKeyboard(splitGap: 220), _QwertyKeyboard(rowHeight: 70.4)]) {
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
        expect(cycle('w', OskFocusDirection.down), ['w', 's', 'z', 'symbols', 'w']);
        expect(cycle('w', OskFocusDirection.up), ['w', 'symbols', 'z', 'a', 'w']);
        for (final name in keyboard.names) {
          for (final direction in [OskFocusDirection.down, OskFocusDirection.up]) {
            final path = cycle(name, direction);
            expect(path.last, name, reason: '$name $direction: $path');
            expect(path.length, lessThanOrEqualTo(5), reason: '$name $direction: $path');
          }
        }
      }
    });
  });
}
