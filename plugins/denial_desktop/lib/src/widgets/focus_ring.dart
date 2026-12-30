import 'package:flutter/widgets.dart';
import 'package:denial_flutter_sdk/shell_theme.dart';

/// The accent focus ring shared by keyboard/gamepad navigation surfaces.
class FocusRing extends StatelessWidget {
  const FocusRing({
    super.key,
    this.radius = 20,
    this.width = 3,
    this.fillOpacity = 0,
    this.glowBlur = 0,
    this.glowSpread = 0,
  });

  final double radius;
  final double width;
  final double fillOpacity;
  final double glowBlur;
  final double glowSpread;

  @override
  Widget build(BuildContext context) {
    final accent = ShellTheme.of(context).accentPalette.primary;
    return IgnorePointer(
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: fillOpacity > 0 ? accent.withValues(alpha: fillOpacity) : null,
          border: Border.all(color: accent, width: width),
          borderRadius: BorderRadius.circular(radius),
          boxShadow: glowBlur > 0
              ? [
                  BoxShadow(
                    color: accent.withValues(alpha: 0.45),
                    blurRadius: glowBlur,
                    spreadRadius: glowSpread,
                  ),
                ]
              : null,
        ),
      ),
    );
  }
}
