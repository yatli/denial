import 'package:denial_flutter_sdk/theme.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart' show Icons;
import 'performance.dart';
class PerformanceCardBody extends ConsumerWidget {
  const PerformanceCardBody({super.key});
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final provider = ref.watch(performanceProvider);
    final sample = provider.asData?.value;
    final c = context.shellColors;
    final base = ShellText.base;
    Widget stat(IconData icon, String label, String value, String detail) =>
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(icon, size: 16, color: c.textSecondary),
                const SizedBox(width: 6),
                Text(
                  label,
                  style: base.copyWith(
                    color: c.textSecondary,
                    fontSize: 12,
                    height: 1.1,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              value,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: base.copyWith(
                color: c.textPrimary,
                fontSize: 20,
                height: 1.1,
                fontWeight: FontWeight.w700,
                fontFeatures: const [FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 3),
            Text(
              detail,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: base.copyWith(
                color: c.textTertiary,
                fontSize: 11,
                height: 1.15,
              ),
            ),
          ],
        );
    final skin = sample?.skinCelsius;
    final soc = sample?.socCelsius;
    final batt = sample?.batteryCelsius;
    final down = sample?.downBytesPerSecond;
    final up = sample?.upBytesPerSecond;
    final tempDetails = [
      if (skin != null) 'skin',
      if (soc != null) 'SoC ${formatTemperature(soc)}',
      if (batt != null) 'battery ${formatTemperature(batt)}',
    ].join(' · ');
    final tempValue = switch (skin ?? soc) {
      final v? => formatTemperature(v),
      null => '—',
    };
    final netValue = down != null && up != null
        ? '↓${formatRate(down)}/s ↑${formatRate(up)}/s'
        : '—';
    final watts = sample?.powerWatts;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.speed, size: 18, color: c.textPrimary),
            const SizedBox(width: 8),
            Text(
              'Performance',
              style: base.copyWith(
                color: c.textPrimary,
                fontSize: 15,
                height: 1.1,
                fontWeight: FontWeight.w700,
              ),
            ),
          ],
        ),
        const SizedBox(height: 14),
        if (sample == null)
          Text(
            provider.hasError ? 'Performance data unavailable' : 'Reading…',
            style: base.copyWith(color: c.textSecondary, fontSize: 13),
          )
        else
          Wrap(
            spacing: 28,
            runSpacing: 14,
            children: [
              SizedBox(
                width: 180,
                child: stat(
                  watts == null
                      ? Icons.power
                      : (sample.powering ? Icons.bolt : Icons.power),
                  'Power',
                  watts == null ? '—' : formatWatts(watts),
                  watts == null
                      ? 'power supply unavailable'
                      : (sample.powering ? 'external supply / charging' : 'battery draw'),
                ),
              ),
              SizedBox(
                width: 180,
                child: stat(
                  Icons.thermostat,
                  'Temperature',
                  tempValue,
                  tempDetails.isEmpty ? 'no thermal zone' : tempDetails,
                ),
              ),
              SizedBox(
                width: 180,
                child: stat(
                  Icons.swap_vert,
                  'Network',
                  netValue,
                  sample.networkInterface == null
                      ? 'no default route'
                      : 'on ${sample.networkInterface}',
                ),
              ),
            ],
          ),
      ],
    );
  }
}
