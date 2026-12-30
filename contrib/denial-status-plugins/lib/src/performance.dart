import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'performance_core.dart';
export 'performance_core.dart';
final performanceProvider = StreamProvider.autoDispose<PerformanceSample>(
  (ref) => performanceSamplerStream(PerformanceSampler()),
);
