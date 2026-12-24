import 'dart:math' as math;

/// A key's drawn rectangle, for [oskFocusNeighbour].
///
/// Positions are in the keyboard panel's logical pixels; the focus navigation
/// only compares them, so any consistent origin works.
class OskFocusRect {
  const OskFocusRect(this.left, this.top, this.width, this.height);

  final double left;
  final double top;
  final double width;
  final double height;

  double get right => left + width;
  double get bottom => top + height;
  double get centerX => left + width / 2;
  double get centerY => top + height / 2;
}

/// One direction of D-pad or left-stick movement.
enum OskFocusDirection { up, down, left, right }

/// Exact geometry ties (the staggered rows put some keys equidistant from two
/// keys above or below) differ only in floating-point noise; compare within
/// this many logical pixels.
const double _tolerance = 0.5;

/// The key that focus moves to from key [from] in [direction], or null if
/// there is nowhere to go (fewer than two keys).
///
/// Left and right stay on the key's own row (keys whose rectangles overlap
/// vertically) and wrap from that row's edge to its other end.
///
/// Up and down stay on the key's column lane: they pick the nearest row above
/// or below, then the key in that row covering [anchorX] (or the current key's
/// centre when [anchorX] is null), preferring the smallest gap to that lane,
/// then the nearest horizontal centre. Exact stagger ties choose the left key
/// going up and the right key going down. Passing the vertical run's original
/// [anchorX] keeps the lane through wide or staggered bottom-row keys, so a
/// held direction cycles the same keys instead of drifting sideways.
///
/// Only a row or column with no other key falls back to the nearest key ahead
/// on the board, without preferring an adjacent row or column.
int? oskFocusNeighbour({
  required List<OskFocusRect> rects,
  required int from,
  required OskFocusDirection direction,
  double? anchorX,
}) {
  if (from < 0 || from >= rects.length) return null;
  final source = rects[from];
  if (direction == OskFocusDirection.left ||
      direction == OskFocusDirection.right) {
    return _horizontalNeighbour(rects, from, direction);
  }
  return _verticalNeighbour(rects, from, direction, anchorX ?? source.centerX);
}

int? _horizontalNeighbour(
  List<OskFocusRect> rects,
  int from,
  OskFocusDirection direction,
) {
  final source = rects[from];
  final right = direction == OskFocusDirection.right;

  double primary(OskFocusRect key) =>
      right ? key.centerX - source.centerX : source.centerX - key.centerX;
  double cross(OskFocusRect key) => (key.centerY - source.centerY).abs();
  bool sameRow(OskFocusRect key) {
    final overlap =
        math.min(source.bottom, key.bottom) - math.max(source.top, key.top);
    return overlap > math.min(source.height, key.height) * 0.35;
  }

  // 1. The closest key ahead on the same row.
  int? best;
  var bestPrimary = double.infinity;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final key = rects[index];
    if (!sameRow(key)) continue;
    final ahead = primary(key);
    if (ahead <= _tolerance) continue;
    if (ahead < bestPrimary - _tolerance ||
        (ahead <= bestPrimary + _tolerance &&
            (best == null || cross(key) < cross(rects[best]) - _tolerance))) {
      bestPrimary = math.min(bestPrimary, ahead);
      best = index;
    }
  }
  if (best != null) return best;

  // 2. At the row's edge, wrap to its opposite end.
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final key = rects[index];
    if (!sameRow(key)) continue;
    final behind = primary(key);
    if (behind >= -_tolerance) continue;
    if (behind < bestPrimary - _tolerance ||
        (behind <= bestPrimary + _tolerance &&
            (best == null || cross(key) < cross(rects[best]) - _tolerance))) {
      bestPrimary = math.min(bestPrimary, behind);
      best = index;
    }
  }
  if (best != null) return best;

  // 3. A row with no other key: the nearest key ahead on the board.
  var bestScore = double.infinity;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final key = rects[index];
    final ahead = primary(key);
    if (ahead <= _tolerance) continue;
    final score = ahead + cross(key) * 2.2;
    if (score < bestScore) {
      bestScore = score;
      best = index;
    }
  }
  if (best != null) return best;

  // 4. Nothing ahead anywhere: the nearest key behind.
  bestScore = double.infinity;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final key = rects[index];
    final behind = primary(key);
    if (behind >= -_tolerance) continue;
    final score = -behind + cross(key) * 2.2;
    if (score < bestScore) {
      bestScore = score;
      best = index;
    }
  }
  return best;
}

int? _verticalNeighbour(
  List<OskFocusRect> rects,
  int from,
  OskFocusDirection direction,
  double laneX,
) {
  final source = rects[from];
  final up = direction == OskFocusDirection.up;

  double ahead(OskFocusRect key) =>
      up ? source.centerY - key.centerY : key.centerY - source.centerY;

  // 1. The nearest row above/below that has keys.
  var nearest = double.infinity;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final distance = ahead(rects[index]);
    if (distance > _tolerance && distance < nearest) nearest = distance;
  }
  if (nearest.isFinite) {
    return _bestInRow(
      rects,
      from,
      direction,
      laneX,
      (rect) => (ahead(rect) - nearest).abs() <= _tolerance,
    );
  }

  // 2. At the top or bottom edge, wrap to the farthest row the other way.
  var farthest = double.infinity;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final distance = ahead(rects[index]);
    if (distance < -_tolerance && distance < farthest) farthest = distance;
  }
  if (farthest.isFinite) {
    return _bestInRow(
      rects,
      from,
      direction,
      laneX,
      (rect) => (ahead(rect) - farthest).abs() <= _tolerance,
    );
  }
  return null;
}

/// The key in the selected row whose horizontal extent best matches [laneX]:
/// smallest gap to the lane, then nearest centre, then the stagger tie-break
/// (left going up, right going down).
int _bestInRow(
  List<OskFocusRect> rects,
  int from,
  OskFocusDirection direction,
  double laneX,
  bool Function(OskFocusRect rect) inRow,
) {
  int? best;
  for (var index = 0; index < rects.length; index++) {
    if (index == from) continue;
    final key = rects[index];
    if (!inRow(key)) continue;
    if (best == null || _betterVertical(rects[best], key, direction, laneX)) {
      best = index;
    }
  }
  return best!;
}

double _gapToLane(OskFocusRect rect, double laneX) {
  if (laneX < rect.left) return rect.left - laneX;
  if (laneX > rect.right) return laneX - rect.right;
  return 0;
}

bool _betterVertical(
  OskFocusRect current,
  OskFocusRect candidate,
  OskFocusDirection direction,
  double laneX,
) {
  final gapDelta = _gapToLane(candidate, laneX) - _gapToLane(current, laneX);
  if (gapDelta.abs() > _tolerance) return gapDelta < 0;
  final centreDelta =
      (candidate.centerX - laneX).abs() - (current.centerX - laneX).abs();
  if (centreDelta.abs() > _tolerance) return centreDelta < 0;
  return direction == OskFocusDirection.up
      ? candidate.centerX < current.centerX
      : candidate.centerX > current.centerX;
}
