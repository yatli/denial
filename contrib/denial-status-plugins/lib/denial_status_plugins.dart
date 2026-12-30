@Plugin()
library;
import 'package:denial_flutter_sdk/dashboard.dart';
import 'package:denial_flutter_sdk/status_bar.dart';
import 'package:denial_sdk/composition.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart' show Icons;
import 'src/gamepad_state.dart';
import 'src/performance.dart';
import 'src/performance_card.dart';
double _logicalWidth(BuildContext context) {
  final w = MediaQuery.sizeOf(context).width;
  final s = MediaQuery.textScalerOf(context).scale(1.0);
  return s > 0 ? w / s : w;
}
@Provides(ShellStatusMark)
final class GamepadModeMark implements ShellStatusMark {
  const GamepadModeMark();
  @override
  String get id => 'denial_status_plugins.gamepad.1.mode';
  @override
  StatusMarkState? watch(BuildContext context, WidgetRef ref) {
    final s = ref.watch(gamepadStateProvider).asData?.value;
    if (s == null) return null;
    return switch (s.mode) {
      GamepadMode.passthrough => const StatusMarkState(
        icon: Icons.sports_esports,
        label: 'Gamepad passthrough mode',
      ),
      GamepadMode.mouseKeyboard => const StatusMarkState(
        icon: Icons.mouse,
        label: 'Mouse and keyboard mode',
      ),
      GamepadMode.aware => const StatusMarkState(
        icon: Icons.gamepad,
        label: 'Gamepad-aware UI mode',
      ),
    };
  }
}
abstract class _LatchMark implements ShellStatusMark {
  const _LatchMark(this.order, this.latch, this.title);
  final int order;
  final String latch;
  final String title;
  @override
  String get id => 'denial_status_plugins.gamepad.$order.latch.$latch';
  @override
  StatusMarkState? watch(BuildContext context, WidgetRef ref) {
    final s = ref.watch(gamepadStateProvider).asData?.value;
    return s != null && s.mode == GamepadMode.mouseKeyboard && s.hasLatch(latch)
        ? StatusMarkState(text: title, label: '$title latched', private: true)
        : null;
  }
}
@Provides(ShellStatusMark)
final class Latch1CtrlMark extends _LatchMark { const Latch1CtrlMark() : super(2, 'ctrl', 'Ctrl'); }
@Provides(ShellStatusMark)
final class Latch2AltMark extends _LatchMark { const Latch2AltMark() : super(3, 'alt', 'Alt'); }
@Provides(ShellStatusMark)
final class Latch3ShiftMark extends _LatchMark { const Latch3ShiftMark() : super(4, 'shift', 'Shift'); }
@Provides(ShellStatusMark)
final class Latch4EscMark extends _LatchMark { const Latch4EscMark() : super(5, 'esc', 'Esc'); }
@Provides(ShellStatusMark)
final class Latch5SuperMark extends _LatchMark { const Latch5SuperMark() : super(6, 'super', 'Super'); }
@Provides(ShellStatusMark)
final class Perf1PowerMark implements ShellStatusMark {
  const Perf1PowerMark();
  @override
  String get id => 'denial_status_plugins.performance.7.power';
  @override
  StatusMarkState? watch(BuildContext context, WidgetRef ref) {
    if (_logicalWidth(context) < 480) return null;
    final s = ref.watch(performanceProvider).asData?.value;
    final w = s?.powerWatts;
    if (s == null || w == null) return null;
    return StatusMarkState(
      icon: s.powering ? Icons.bolt : null,
      text: formatWatts(w),
      label: s.powering
          ? 'Power ${w.toStringAsFixed(1)} watts incoming'
          : 'Power draw ${w.toStringAsFixed(1)} watts',
      private: true,
    );
  }
}
@Provides(ShellStatusMark)
final class Perf2TemperatureMark implements ShellStatusMark {
  const Perf2TemperatureMark();
  @override
  String get id => 'denial_status_plugins.performance.8.temperature';
  @override
  StatusMarkState? watch(BuildContext context, WidgetRef ref) {
    if (_logicalWidth(context) < 640) return null;
    final s = ref.watch(performanceProvider).asData?.value;
    if (s == null) return null;
    final skin = s.skinCelsius;
    final c = skin ?? s.socCelsius;
    if (c == null) return null;
    return StatusMarkState(
      icon: Icons.thermostat,
      text: formatTemperature(c),
      label: skin != null
          ? 'Skin temperature ${c.round()} degrees Celsius'
          : 'SoC temperature ${c.round()} degrees Celsius',
      private: true,
    );
  }
}
@Provides(ShellStatusMark)
final class Perf3NetworkMark implements ShellStatusMark {
  const Perf3NetworkMark();
  @override
  String get id => 'denial_status_plugins.performance.9.network';
  @override
  StatusMarkState? watch(BuildContext context, WidgetRef ref) {
    if (_logicalWidth(context) < 760) return null;
    final s = ref.watch(performanceProvider).asData?.value;
    final down = s?.downBytesPerSecond;
    final up = s?.upBytesPerSecond;
    if (down == null || up == null) return null;
    return StatusMarkState(
      text: '↓${formatRate(down)} ↑${formatRate(up)}',
      label: 'Network down ${describeRate(down)}, up ${describeRate(up)}',
      private: true,
    );
  }
}
@Provides(ShellDashboardCard)
final class PerformanceDashboardCard implements ShellDashboardCard {
  const PerformanceDashboardCard();
  @override
  String get id => 'denial_status_plugins.performance.card';
  @override
  Widget build(BuildContext context) => const PerformanceCardBody();
}
