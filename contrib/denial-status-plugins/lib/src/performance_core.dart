import 'dart:async';
import 'dart:io';
const String _batterySupply = '/sys/class/power_supply/qcom-battmgr-bat';
const String _usbSupply = '/sys/class/power_supply/qcom-battmgr-usb';
class PerformanceSample {
  const PerformanceSample({required this.powerWatts, required this.powering, required this.skinCelsius, required this.socCelsius, required this.batteryCelsius, required this.downBytesPerSecond, required this.upBytesPerSecond, required this.networkInterface});
  final double? powerWatts;
  final bool powering;
  final double? skinCelsius, socCelsius, batteryCelsius;
  final double? downBytesPerSecond, upBytesPerSecond;
  final String? networkInterface;
}
enum ThermalZoneKind { cpu, gpu, skin, quiet, battery, other }
ThermalZoneKind classifyThermalZone(String type) {
  final t = type.trim();
  if (t.startsWith('cpu-') || t.startsWith('cpullc-')) return ThermalZoneKind.cpu;
  if (t.startsWith('gpuss-')) return ThermalZoneKind.gpu;
  return switch (t) {
    'skin-thermal' => ThermalZoneKind.skin,
    'quiet-thermal' => ThermalZoneKind.quiet,
    'qcom-battmgr-bat' || 'batt-thermal' => ThermalZoneKind.battery,
    _ => ThermalZoneKind.other,
  };
}
class NetworkRateTracker {
  String? _iface;
  int? _rx, _tx, _at;
  void reset() { _iface = null; _rx = _tx = _at = null; }
  ({double? down, double? up}) update({required String? interface, required int? rx, required int? tx, required int nowMs}) {
    if (interface == null || rx == null || tx == null) { reset(); return (down: null, up: null); }
    double? down, up;
    if (_iface == interface && _rx != null && _tx != null && _at != null) {
      final s = (nowMs - _at!) / 1000.0;
      if (s > 0.1 && rx >= _rx! && tx >= _tx!) { down = (rx - _rx!) / s; up = (tx - _tx!) / s; }
    }
    _iface = interface; _rx = rx; _tx = tx; _at = nowMs;
    return (down: down, up: up);
  }
}
({double? watts, bool incoming}) computePowerWatts({int? batteryCurrentUa, int? batteryVoltageUv, bool usbOnline = false, int? usbCurrentUa, int? usbVoltageUv}) {
  final battery = (batteryCurrentUa != null && batteryVoltageUv != null) ? batteryCurrentUa * batteryVoltageUv / 1e12 : null;
  final usb = (usbOnline && usbCurrentUa != null && usbVoltageUv != null && usbCurrentUa > 0 && usbVoltageUv > 0) ? usbCurrentUa * usbVoltageUv / 1e12 : null;
  if (usb != null && usb > 0.05) return (watts: usb, incoming: true);
  if (battery == null) return (watts: null, incoming: false);
  if (battery < -0.05) return (watts: -battery, incoming: false);
  if (battery > 0.05) return (watts: battery, incoming: true);
  return (watts: 0.0, incoming: usbOnline);
}
class _ThermalZones {
  final Map<ThermalZoneKind, List<String>> _p = {for (final k in ThermalZoneKind.values) k: <String>[]};
  void add(ThermalZoneKind k, String path) { if (k != ThermalZoneKind.other) _p[k]!.add(path); }
  Future<double?> maxFor(ThermalZoneKind k) => _readMaxCelsius(_p[k] ?? const <String>[]);
  bool get isEmpty => ThermalZoneKind.values.every((k) => _p[k]!.isEmpty);
}
class PerformanceSampler {
  final Stopwatch _clock = Stopwatch()..start();
  final NetworkRateTracker _network = NetworkRateTracker();
  _ThermalZones? _zones;
  Future<PerformanceSample> sample() async {
    var z = _zones ??= await _discoverThermalZones();
    if (z.isEmpty) { _zones = null; z = _ThermalZones(); }
    final p = await _readPower();
    final t = await _readTemperatures(z);
    final n = await _readNetworkRate();
    return PerformanceSample(powerWatts: p.watts, powering: p.incoming, skinCelsius: t.skin, socCelsius: t.soc, batteryCelsius: t.battery, downBytesPerSecond: n.down, upBytesPerSecond: n.up, networkInterface: n.interface);
  }
  Future<({double? watts, bool incoming})> _readPower() async {
    final current = await _readInt('$_batterySupply/current_now');
    final volt = await _readInt('$_batterySupply/voltage_now');
    final usbOn = (await _readInt('$_usbSupply/online') ?? 0) == 1;
    final usbCur = usbOn ? await _readInt('$_usbSupply/current_now') : null;
    final usbVolt = usbOn ? await _readInt('$_usbSupply/voltage_now') : null;
    return computePowerWatts(batteryCurrentUa: current, batteryVoltageUv: volt, usbOnline: usbOn, usbCurrentUa: usbCur, usbVoltageUv: usbVolt);
  }
  Future<({double? skin, double? soc, double? battery})> _readTemperatures(_ThermalZones z) async {
    final skin = (await z.maxFor(ThermalZoneKind.skin)) ?? (await z.maxFor(ThermalZoneKind.quiet));
    final cpu = await z.maxFor(ThermalZoneKind.cpu);
    final gpu = await z.maxFor(ThermalZoneKind.gpu);
    final soc = cpu == null ? gpu : (gpu == null ? cpu : (cpu > gpu ? cpu : gpu));
    return (skin: skin, soc: soc, battery: await z.maxFor(ThermalZoneKind.battery));
  }
  Future<({double? down, double? up, String? interface})> _readNetworkRate() async {
    final route = await _readText('/proc/net/route');
    final iface = route == null ? null : defaultRouteInterface(route);
    if (iface == null) {
      _network.update(interface: null, rx: null, tx: null, nowMs: _clock.elapsedMilliseconds);
      return (down: null, up: null, interface: null);
    }
    final rx = await _readInt('/sys/class/net/$iface/statistics/rx_bytes');
    final tx = await _readInt('/sys/class/net/$iface/statistics/tx_bytes');
    final r = _network.update(interface: iface, rx: rx, tx: tx, nowMs: _clock.elapsedMilliseconds);
    return (down: r.down, up: r.up, interface: iface);
  }
}
Stream<PerformanceSample> performanceSamplerStream(
  PerformanceSampler sampler, {
  Duration interval = const Duration(seconds: 1),
}) {
  late final StreamController<PerformanceSample> ctl;
  Timer? timer;
  var busy = false, closed = false;
  Future<void> tick() async {
    if (busy || closed) return;
    busy = true;
    try {
      final s = await sampler.sample();
      if (!closed && !ctl.isClosed) ctl.add(s);
    } on Object {
    } finally {
      busy = false;
    }
  }
  ctl = StreamController<PerformanceSample>(
    onListen: () { unawaited(tick()); timer = Timer.periodic(interval, (_) => unawaited(tick())); },
    onCancel: () { closed = true; timer?.cancel(); timer = null; },
  );
  return ctl.stream;
}
Future<_ThermalZones> _discoverThermalZones() async {
  final z = _ThermalZones();
  try {
    await for (final e in Directory('/sys/class/thermal').list()) {
      final name = e.path.split('/').last;
      if (!name.startsWith('thermal_zone')) continue;
      final type = (await _readText('${e.path}/type'))?.trim();
      if (type != null) z.add(classifyThermalZone(type), '${e.path}/temp');
    }
  } on FileSystemException {
  }
  return z;
}
Future<double?> _readMaxCelsius(List<String> paths) async {
  if (paths.isEmpty) return null;
  double? best;
  for (final v in await Future.wait(paths.map(_readCelsius))) {
    if (v != null && (best == null || v > best)) best = v;
  }
  return best;
}
Future<double?> _readCelsius(String path) async {
  final milli = await _readInt(path);
  return milli == null ? null : milli / 1000.0;
}
String? defaultRouteInterface(String routeTable) {
  String? best;
  int? bestMetric;
  for (final line in routeTable.split('\n').skip(1)) {
    final f = line.trim().split(RegExp(r'\s+'));
    if (f.length < 8 || f[0] == '*' || f[1] != '00000000' || f[7] != '00000000') {
      continue;
    }
    if ((int.tryParse(f[3], radix: 16) ?? 0) & 0x0201 != 1) continue;
    final metric = int.tryParse(f[6]) ?? 0x7fffffff;
    if (bestMetric == null || metric < bestMetric) {
      bestMetric = metric;
      best = f[0];
    }
  }
  return best;
}
Future<String?> _readText(String path) async {
  try {
    return await File(path).readAsString();
  } on FileSystemException {
    return null;
  }
}
Future<int?> _readInt(String path) async {
  final text = await _readText(path);
  return text == null ? null : int.tryParse(text.trim());
}
String formatWatts(double watts) => '${watts.abs().toStringAsFixed(1)}W';
String formatTemperature(double celsius) => '${celsius.round()}°C';
({String number, String unit, String spokenUnit}) _rateParts(
  double bytesPerSecond,
) {
  if (bytesPerSecond < 1023.5) {
    return (number: '${bytesPerSecond.round()}', unit: 'B', spokenUnit: 'bytes');
  }
  final k = bytesPerSecond / 1024.0;
  if (k < 9.95) {
    return (number: k.toStringAsFixed(1), unit: 'K', spokenUnit: 'kilobytes');
  }
  if (k < 999.5) {
    return (number: '${k.round()}', unit: 'K', spokenUnit: 'kilobytes');
  }
  final m = bytesPerSecond / 1048576.0;
  if (m < 9.95) {
    return (number: m.toStringAsFixed(1), unit: 'M', spokenUnit: 'megabytes');
  }
  return (number: '${m.round()}', unit: 'M', spokenUnit: 'megabytes');
}
String formatRate(double bytesPerSecond) {
  final p = _rateParts(bytesPerSecond);
  return '${p.number}${p.unit}';
}
String describeRate(double bytesPerSecond) {
  final p = _rateParts(bytesPerSecond);
  return '${p.number} ${p.spokenUnit} per second';
}
