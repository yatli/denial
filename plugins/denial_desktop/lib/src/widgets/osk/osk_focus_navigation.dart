import 'dart:math' as math;
class OskFocusRect {
  const OskFocusRect(this.left, this.top, this.width, this.height);
  final double left, top, width, height;
  double get right => left + width;
  double get bottom => top + height;
  double get centerX => left + width / 2;
  double get centerY => top + height / 2;
}
enum OskFocusDirection { up, down, left, right }
const double _tolerance = 0.5;
/// Neighbour for D-pad/stick focus: same-row or same-column line with wrap,
/// anchored to the held vertical lane when [anchorX] is given.
int? oskFocusNeighbour({
  required List<OskFocusRect> rects,
  required int from,
  required OskFocusDirection direction,
  double? anchorX,
}) {
  if (from < 0 || from >= rects.length) return null;
  if (direction == OskFocusDirection.left || direction == OskFocusDirection.right) {
    return _horizontalNeighbour(rects, from, direction);
  }
  return _verticalNeighbour(rects, from, direction, anchorX ?? rects[from].centerX);
}
int? _horizontalNeighbour(List<OskFocusRect> rects, int from, OskFocusDirection direction) {
  final source = rects[from];
  final right = direction == OskFocusDirection.right;
  double primary(OskFocusRect key) => right ? key.centerX - source.centerX : source.centerX - key.centerX;
  double cross(OskFocusRect key) => (key.centerY - source.centerY).abs();
  bool sameRow(OskFocusRect key) {
    final overlap = math.min(source.bottom, key.bottom) - math.max(source.top, key.top);
    return overlap > math.min(source.height, key.height) * 0.35;
  }
  int? pickRow(bool ahead) {
    int? best;
    var bestPrimary = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      if (!sameRow(key)) continue;
      final p = primary(key);
      if (ahead ? p <= _tolerance : p >= -_tolerance) continue;
      if (p < bestPrimary - _tolerance ||
          (p <= bestPrimary + _tolerance &&
              (best == null || cross(key) < cross(rects[best]) - _tolerance))) {
        bestPrimary = math.min(bestPrimary, p);
        best = index;
      }
    }
    return best;
  }
  int? pickBoard(bool ahead) {
    int? best;
    var bestScore = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final key = rects[index];
      final p = primary(key);
      if (ahead ? p <= _tolerance : p >= -_tolerance) continue;
      final score = (ahead ? p : -p) + cross(key) * 2.2;
      if (score < bestScore) {
        bestScore = score;
        best = index;
      }
    }
    return best;
  }
  return pickRow(true) ?? pickRow(false) ?? pickBoard(true) ?? pickBoard(false);
}
int? _verticalNeighbour(
  List<OskFocusRect> rects,
  int from,
  OskFocusDirection direction,
  double laneX,
) {
  final source = rects[from];
  final up = direction == OskFocusDirection.up;
  double ahead(OskFocusRect key) => up ? source.centerY - key.centerY : key.centerY - source.centerY;
  int? pickRow(bool adjacent) {
    var target = double.infinity;
    for (var index = 0; index < rects.length; index++) {
      if (index == from) continue;
      final distance = ahead(rects[index]);
      if (adjacent ? (distance > _tolerance && distance < target) : (distance < -_tolerance && distance < target)) {
        target = distance;
      }
    }
    if (!target.isFinite) return null;
    return _bestInRow(rects, from, direction, laneX, (rect) => (ahead(rect) - target).abs() <= _tolerance);
  }
  return pickRow(true) ?? pickRow(false);
}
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
    if (best == null || _betterVertical(rects[best], key, direction, laneX)) best = index;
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
  final centreDelta = (candidate.centerX - laneX).abs() - (current.centerX - laneX).abs();
  if (centreDelta.abs() > _tolerance) return centreDelta < 0;
  return direction == OskFocusDirection.up ? candidate.centerX < current.centerX : candidate.centerX > current.centerX;
}
