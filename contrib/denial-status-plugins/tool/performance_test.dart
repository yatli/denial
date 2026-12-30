import 'dart:async';
import 'dart:io';
import 'package:denial_status_plugins/src/performance_core.dart';
var _fails = 0, _total = 0;
void eq(String n, Object? got, Object? want) {
  _total++;
  if (got != want) {
    _fails++;
    print('FAIL $n: got=$got want=$want');
  }
}
void ok(String n, bool cond, [Object? detail]) {
  _total++;
  if (!cond) {
    _fails++;
    print('FAIL $n :: $detail');
  }
}
Future<void> main() async {
  for (final (w, s) in [(0.0, '0.0W'), (2.24, '2.2W'), (-3.5, '3.5W')]) {
    eq('watts $w', formatWatts(w), s);
  }
  for (final (c, s) in [(38.4, '38°C'), (38.6, '39°C')]) {
    eq('temp $c', formatTemperature(c), s);
  }
  for (final (b, s) in <(double, String)>[
    (0.0, '0B'), (123.4, '123B'), (1023.4, '1023B'), (1023.5, '1.0K'),
    (1536.0, '1.5K'), (9.5 * 1024, '9.5K'), (9.95 * 1024, '10K'),
    (999.0 * 1024, '999K'), (999.5 * 1024, '1.0M'), (2 * 1048576, '2.0M'),
    (12 * 1048576, '12M'),
  ]) {
    eq('rate $b', formatRate(b), s);
  }
  for (final (b, s) in <(double, String)>[
    (1023.4, '1023 bytes per second'),
    (1536.0, '1.5 kilobytes per second'),
    (12 * 1024, '12 kilobytes per second'),
    (2.5 * 1048576, '2.5 megabytes per second'),
    (12 * 1048576, '12 megabytes per second'),
  ]) {
    eq('describe $b', describeRate(b), s);
  }
  const h = 'Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n';
  for (final (name, input, want) in <(String, String, String?)>[
    ('metric', 'wlp1s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n'
        'usb0\t00000000\t00000000\t0001\t0\t0\t100\t00000000\t0\t0\t0\n', 'usb0'),
    ('dest', 'wlp1s0\t00FFFFFF\t0101A8C0\t0003\t0\t0\t0\t00000000\t0\t0\t0\n', null),
    ('mask', 'wlp1s0\t00000000\t0101A8C0\t0003\t0\t0\t0\tFF000000\t0\t0\t0\n', null),
    ('down', 'wlp1s0\t00000000\t0101A8C0\t0002\t0\t0\t0\t00000000\t0\t0\t0\n', null),
    ('star', '*\t00000000\t0101A8C0\t0003\t0\t0\t0\t00000000\t0\t0\t0\n', null),
    ('header only', '', null),
    ('malformed', 'broken\nwlp1s0\t00000000\t0101A8C0\t0003\t0\t0\t5\t00000000\t0\t0\t0\n', 'wlp1s0'),
  ]) {
    eq('route $name', defaultRouteInterface('$h$input'), want);
  }
  for (final (t, k) in [
    ('cpu-0-0-0-thermal', ThermalZoneKind.cpu),
    ('cpullc-1-0-thermal', ThermalZoneKind.cpu),
    ('gpuss-3-thermal', ThermalZoneKind.gpu),
    ('skin-thermal', ThermalZoneKind.skin),
    ('quiet-thermal', ThermalZoneKind.quiet),
    ('qcom-battmgr-bat', ThermalZoneKind.battery),
    ('batt-thermal', ThermalZoneKind.battery),
    ('batt2-thermal', ThermalZoneKind.other),
    ('ddr-thermal', ThermalZoneKind.other),
    (' skin-thermal ', ThermalZoneKind.skin),
  ]) {
    eq('thermal $t', classifyThermalZone(t), k);
  }
  var p = computePowerWatts(batteryCurrentUa: -1000000, batteryVoltageUv: 4000000);
  ok('power discharge', p.watts == 4.0 && !p.incoming, p);
  p = computePowerWatts(
    batteryCurrentUa: -500000, batteryVoltageUv: 4000000,
    usbOnline: true, usbCurrentUa: 1000000, usbVoltageUv: 5000000,
  );
  ok('power usb wins', p.watts == 5.0 && p.incoming, p);
  p = computePowerWatts(
    batteryCurrentUa: 1000000, batteryVoltageUv: 4000000,
    usbOnline: true, usbCurrentUa: 0, usbVoltageUv: 0,
  );
  ok('power charge pump', p.watts == 4.0 && p.incoming, p);
  p = computePowerWatts(batteryCurrentUa: 0, batteryVoltageUv: 4000000, usbOnline: true);
  ok('power idle plugged', p.watts == 0.0 && p.incoming, p);
  p = computePowerWatts();
  ok('power no data', p.watts == null && !p.incoming, p);
  p = computePowerWatts(batteryCurrentUa: -10000, batteryVoltageUv: 4000000);
  ok('power small threshold', p.watts == 0.0 && !p.incoming, p);
  final tr = NetworkRateTracker();
  var r = tr.update(interface: 'wlp1s0', rx: 1000, tx: 500, nowMs: 0);
  ok('net first null', r.down == null && r.up == null, r);
  r = tr.update(interface: 'wlp1s0', rx: 3000, tx: 1500, nowMs: 1000);
  ok('net rate', r.down == 2000 && r.up == 1000, r);
  r = tr.update(interface: 'wlp1s0', rx: 3050, tx: 1520, nowMs: 1050);
  ok('net short dt null', r.down == null && r.up == null, r);
  r = tr.update(interface: 'wlp1s0', rx: 4050, tx: 2020, nowMs: 2050);
  ok('net rebaseline after short dt', r.down == 1000 && r.up == 500, r);
  r = tr.update(interface: 'wlp1s0', rx: 100, tx: 50, nowMs: 3050);
  ok('net counter reset null', r.down == null && r.up == null, r);
  r = tr.update(interface: 'wlp1s0', rx: 1100, tx: 1050, nowMs: 4050);
  ok('net resumes after reset', r.down == 1000 && r.up == 1000, r);
  r = tr.update(interface: 'usb0', rx: 2000, tx: 2000, nowMs: 5050);
  ok('net iface change null', r.down == null && r.up == null, r);
  r = tr.update(interface: 'usb0', rx: 3000, tx: 2500, nowMs: 6050);
  ok('net new iface rate', r.down == 1000 && r.up == 500, r);
  r = tr.update(interface: null, rx: null, tx: null, nowMs: 7050);
  ok('net reset null', r.down == null && r.up == null, r);
  r = tr.update(interface: 'usb0', rx: 4000, tx: 3500, nowMs: 8050);
  ok('net rebaseline after reset', r.down == null && r.up == null, r);
  final sw = Stopwatch()..start();
  final first = await performanceSamplerStream(
    PerformanceSampler(),
    interval: const Duration(seconds: 10),
  ).first.timeout(const Duration(seconds: 3));
  ok(
    'sampler invariants',
    (first.powerWatts == null || first.powerWatts! >= 0) &&
        (first.downBytesPerSecond == null || first.downBytesPerSecond! >= 0) &&
        (first.upBytesPerSecond == null || first.upBytesPerSecond! >= 0),
    first.powerWatts,
  );
  ok('sampler immediate', sw.elapsedMilliseconds < 2000, sw.elapsedMilliseconds);
  final samples = <PerformanceSample>[];
  final sub = performanceSamplerStream(
    PerformanceSampler(),
    interval: const Duration(milliseconds: 80),
  ).listen(samples.add);
  await Future<void>.delayed(const Duration(milliseconds: 350));
  await sub.cancel();
  ok('sampler periodic', samples.length >= 2, samples.length);
  final count = samples.length;
  await Future<void>.delayed(const Duration(milliseconds: 200));
  ok('sampler stops after cancel', samples.length == count, samples.length);
  print('TOTAL=$_total');
  print(_fails == 0 ? 'ALL OK' : 'FAILURES: $_fails');
  exit(_fails == 0 ? 0 : 1);
}
