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
/// vertically) and wrap from that row's edge to its other end. Up and down
/// stay in the key's own column band (rectangles overlapping horizontally):
/// they pick the nearest row above or below, and within that row the key with
/// the most horizontal overlap with the current key, then the nearest
/// horizontal centre. When the stagger leaves two keys exactly as close (for
/// example `s` between `w` and `e`), up chooses the left key and down the
/// right key, so the pairs stay stable: `s` up is `w`, `w` down is `s`.
///
/// Only a row or column with no other key falls back to the nearest key ahead
/// on the board, without preferring an adjacent row or column.
int? oskFocusNeighbour({
  required List<OskFocusRect> rects,
  required int from,
  required OskFocusDirection direction,
}) {
  if (from < 0 || from >= rects.length) return null;
  final source = rects[from];
  final horizontal =
      direction == OskFocusDirection.left ||
      direction == OskFocusDirection.right;

  double primary(OskFocusRect key) => switch (direction) {
    OskFocusDirection.left => source.centerX - key.centerX,
    OskFocusDirection.right => key.centerX - source.centerX,
    OskFocusDirection.up => source.centerY - key.centerY,
    OskFocusDirection.down => key.centerY - source.centerY,
  };

  double cross(OskFocusRect key) => horizontal
      ? (key.centerY - source.centerY).abs()
      : (key.centerX - source.centerX).abs();

  double overlap(OskFocusRect key) => horizontal
      ? math.min(source.bottom, key.bottom) - math.max(source.top, key.top)
      : math.min(source.right, key.right) - math.max(source.left, key.left);

  bool sameLine(OskFocusRect key) {
    final overlapSize = overlap(key);
    final extent = horizontal
        ? math.min(source.height, key.height)
        : math.min(source.width, key.width);
    return overlapSize > extent * 0.35;
  }

  // 1. The best key ahead on the same row (left/right) or the nearest row
  // above/below in the same column band (up/down).
  int? best;
  if (horizontal) {
    var bestPrimary = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      if (!sameLine(key)) continue;
      final ahead = primary(key);
      if (ahead <= _tolerance) continue;
      if (ahead < bestPrimary - _tolerance ||
          (ahead <= bestPrimary + _tolerance &&
              (best == null || cross(key) < cross(rects[best]) - _tolerance))) {
        bestPrimary = math.min(bestPrimary, ahead);
        best = index;
      }
    }
  } else {
    var nearestRow = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      if (!sameLine(key)) continue;
      final ahead = primary(key);
      if (ahead <= _tolerance) continue;
      if (ahead < nearestRow) nearestRow = ahead;
    }
    if (nearestRow.isFinite) {
      for (var index = 0; index < rects.length; index++) {
        if (index == from) continue;
        final key = rects[index];
        if (!sameLine(key)) continue;
        final ahead = primary(key);
        if (ahead <= _tolerance || ahead > nearestRow + _tolerance) continue;
        if (best == null ||
            _betterVertical(rects[best], key, direction, overlap, source)) {
          best = index;
        }
      }
    }
  }
  if (best != null) return best;

  // 2. At the edge of that row or column, wrap to its opposite end.
  if (horizontal) {
    var bestPrimary = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      if (!sameLine(key)) continue;
      final behind = primary(key);
      if (behind >= -_tolerance) continue;
      if (behind < bestPrimary - _tolerance ||
          (behind <= bestPrimary + _tolerance &&
              (best == null || cross(key) < cross(rects[best]) - _tolerance))) {
        bestPrimary = math.min(bestPrimary, behind);
        best = index;
      }
    }
  } else {
    var farthestRow = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      if (!sameLine(key)) continue;
      final behind = primary(key);
      if (behind >= -_tolerance) continue;
      if (behind < farthestRow) farthestRow = behind;
    }
    if (farthestRow.isFinite) {
      for (var index = 0; index < rects.length; index++) {
        if (index == from) continue;
        final key = rects[index];
        if (!sameLine(key)) continue;
        final behind = primary(key);
        if (behind >= -_tolerance || behind > farthestRow + _tolerance) {
          continue;
        }
        if (best == null ||
            _betterVertical(rects[best], key, direction, overlap, source)) {
          best = index;
        }
      }
    }
  }
  if (best != null) return best;

  // 3. A row or column with no other key: the nearest key ahead on the board.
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

/// Whether vertical candidate [candidate] beats [current]: more horizontal
/// overlap first, then the horizontal centre nearer the source, then the
/// layout-aware tie-break (up prefers the left key, down the right).
bool _betterVertical(
  OskFocusRect current,
  OskFocusRect candidate,
  OskFocusDirection direction,
  double Function(OskFocusRect) overlap,
  OskFocusRect source,
) {
  final overlapDelta = overlap(candidate) - overlap(current);
  if (overlapDelta.abs() > _tolerance) return overlapDelta > 0;
  final currentDistance = (current.centerX - source.centerX).abs();
  final candidateDistance = (candidate.centerX - source.centerX).abs();
  if ((candidateDistance - currentDistance).abs() > _tolerance) {
    return candidateDistance < currentDistance;
  }
  return direction == OskFocusDirection.up
      ? candidate.centerX < current.centerX
      : candidate.centerX > current.centerX;
}
