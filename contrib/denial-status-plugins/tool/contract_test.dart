import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:denial_status_plugins/src/gamepad_socket.dart';
import 'package:denial_status_plugins/src/gamepad_state_core.dart';
var _fails = 0, _total = 0;
void expectTrue(String name, bool ok, [Object? detail]) {
  _total++;
  if (!ok) {
    _fails++;
    print('FAIL $name :: $detail');
  }
}
Future<void> waitUntil(
  bool Function() cond, {
  Duration timeout = const Duration(seconds: 4),
}) async {
  final sw = Stopwatch()..start();
  while (!cond()) {
    if (sw.elapsed > timeout) throw TimeoutException('waitUntil timeout');
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}
Future<void> waitEvent(
  List<GamepadState?> events,
  int before,
  bool Function(GamepadState?) pred,
) => waitUntil(() => events.length > before && pred(events.last));
Future<void> send(Socket s, String data) async {
  s.write(data);
  await s.flush();
}
String stateLine(
  bool connected,
  String mode,
  List<String> latches, {
  int schema = 1,
  bool includeConnected = true,
  int? version = 1,
}) =>
    '{${version == null ? '' : '"v":$version,'}"type":"state","state":{'
    '${includeConnected ? '"connected":$connected,' : ''}'
    '"schema":$schema,"mode":"$mode",'
    '"latches":[${latches.map((l) => '"$l"').join(',')}],"updated_ms":123}}\n';
String paddedStateLine(int bytes, String mode) {
  const pre =
      '{"v":1,"type":"state","state":{"schema":1,"connected":true,"mode":"';
  const mid = '","latches":[],"updated_ms":1,"pad":"';
  const suf = '"}}';
  final n = bytes - pre.length - mode.length - mid.length - suf.length;
  return '$pre$mode$mid${'a' * n}$suf';
}
class FakeServer {
  FakeServer(this.path);
  final String path;
  late ServerSocket server;
  final sockets = <Socket>[];
  final lines = <List<String>>[];
  final done = <Socket>[];
  StreamSubscription? _sub;
  Future<void> start() async {
    final f = File(path);
    if (await f.exists()) await f.delete();
    server = await ServerSocket.bind(
      InternetAddress(path, type: InternetAddressType.unix),
      0,
    );
    _sub = server.listen((s) {
      sockets.add(s);
      final cl = <String>[];
      lines.add(cl);
      s
          .cast<List<int>>()
          .transform(utf8.decoder)
          .transform(const LineSplitter())
          .listen(
            cl.add,
            onError: (Object _) {},
            onDone: () => done.add(s),
          );
    });
  }
  Future<void> stop() async {
    await _sub?.cancel();
    for (final s in sockets) {
      try {
        await s.close();
      } on Object {}
    }
    await server.close();
  }
}
class TestClient {
  TestClient(this.events, this.sub);
  final List<GamepadState?> events;
  final StreamSubscription<GamepadState?> sub;
  Future<void> cancel() => sub.cancel();
}
TestClient startClient(
  List<String> paths, {
  Duration initialBackoff = const Duration(milliseconds: 30),
  Duration maxBackoff = const Duration(milliseconds: 120),
}) {
  final events = <GamepadState?>[];
  final sub = watchGamepadStatus(
    socketPaths: paths,
    initialBackoff: initialBackoff,
    maxBackoff: maxBackoff,
  ).listen(events.add);
  return TestClient(events, sub);
}
Future<void> withFakeServer(
  String prefix,
  Future<void> Function(Directory dir, FakeServer srv, String socket) body,
) async {
  final dir = await Directory.systemTemp.createTemp(prefix);
  final socket = '${dir.path}/gamepad.sock';
  final srv = FakeServer(socket);
  await srv.start();
  try {
    await body(dir, srv, socket);
  } finally {
    await srv.stop();
    if (await dir.exists()) await dir.delete(recursive: true);
  }
}
void stateOk(String n, String line, GamepadMode mode, [Set<String>? latches]) {
  final s = parseGamepadStatusLine(line)?.state;
  expectTrue(
    n,
    s?.mode == mode &&
        (latches == null ||
            (s!.latches.length == latches.length &&
                s.latches.containsAll(latches))),
    s?.latches,
  );
}
void stateHides(String n, String line) {
  final u = parseGamepadStatusLine(line);
  expectTrue(n, u != null && u.state == null, u?.state);
}
Future<void> main() async {
  const modes = {
    'passthrough': GamepadMode.passthrough,
    'gamepad': GamepadMode.passthrough,
    'pad': GamepadMode.passthrough,
    ' PASSTHROUGH ': GamepadMode.passthrough,
    'mk': GamepadMode.mouseKeyboard,
    'mouse_keyboard': GamepadMode.mouseKeyboard,
    'mouse-keyboard': GamepadMode.mouseKeyboard,
    'mousekeyboard': GamepadMode.mouseKeyboard,
    ' MK ': GamepadMode.mouseKeyboard,
    'aware': GamepadMode.aware,
    ' AWARE ': GamepadMode.aware,
    'bogus': null,
  };
  modes.forEach((k, v) => expectTrue('mode $k', GamepadMode.parse(k) == v));
  stateOk('mk latches', stateLine(true, 'mk', ['ctrl', 'shift']),
      GamepadMode.mouseKeyboard, {'ctrl', 'shift'});
  stateOk('aware', stateLine(true, 'aware', []), GamepadMode.aware);
  stateOk('passthrough', stateLine(true, 'passthrough', []),
      GamepadMode.passthrough);
  stateHides('connected false', stateLine(false, 'mk', []));
  stateHides('connected absent',
      stateLine(true, 'mk', [], includeConnected: false));
  stateHides('schema 2', stateLine(true, 'mk', [], schema: 2));
  stateHides('unknown mode', stateLine(true, 'bogus', []));
  stateHides('missing v', stateLine(true, 'aware', [], version: null));
  stateHides('v2', stateLine(true, 'aware', [], version: 2));
  stateHides('missing state map', '{"v":1,"type":"state"}');
  stateHides('non-map state', '{"v":1,"type":"state","state":"nope"}');
  stateOk(
    'latch aliases',
    '{"v":1,"type":"state","state":{"schema":1,"connected":true,"mode":"mk",'
    '"latches":["control","escape","meta","win","cmd","command","logo",'
    '" CTRL ","unknown",42],"updated_ms":1}}',
    GamepadMode.mouseKeyboard,
    {'ctrl', 'esc', 'super'},
  );
  stateOk('latches missing', '{"v":1,"type":"state","state":{"schema":1,'
      '"connected":true,"mode":"mk","updated_ms":1}}', GamepadMode.mouseKeyboard, {});
  stateOk('latches non-list', '{"v":1,"type":"state","state":{"schema":1,'
      '"connected":true,"mode":"mk","latches":"x","updated_ms":1}}',
      GamepadMode.mouseKeyboard, {});
  stateOk('latches mixed', '{"v":1,"type":"state","state":{"schema":1,'
      '"connected":true,"mode":"mk","latches":["ctrl",7,null,"SHIFT"],'
      '"updated_ms":1}}', GamepadMode.mouseKeyboard, {'ctrl', 'shift'});
  expectTrue('declared not state', parseGamepadStatusLine(
      '{"v":1,"type":"declared","ok":true,"id":1}') == null);
  expectTrue('event not state', parseGamepadStatusLine(
      '{"v":1,"type":"event","event":{"type":"home"}}') == null);
  expectTrue('malformed ignored', parseGamepadStatusLine('not json') == null);
  expectTrue('non-map ignored', parseGamepadStatusLine('[]') == null);
  stateOk('trailing whitespace', '${stateLine(true, 'mk', [])}\r\n',
      GamepadMode.mouseKeyboard);
  expectTrue('declared true', parseGamepadDeclaredLine(
      '{"v":1,"type":"declared","ok":true,"id":1}') == true);
  expectTrue('declared false', parseGamepadDeclaredLine(
      '{"v":1,"type":"declared","ok":false,"error":"x"}') == false);
  for (final bad in [
    '{"v":2,"type":"declared","ok":true}',
    '{"type":"declared","ok":true}',
    '{"v":1,"type":"declared"}',
    '{"v":1,"type":"declared","ok":"yes"}',
    stateLine(true, 'mk', []),
  ]) {
    expectTrue('declared invalid $bad', parseGamepadDeclaredLine(bad) == null);
  }
  expectTrue('path env', gamepadSocketPaths(environment: {
        'XDG_RUNTIME_DIR': '/run/user/1000',
      }).single == '/run/user/1000/denial/gamepad.sock');
  expectTrue('path trailing slash', gamepadSocketPaths(environment: {
        'XDG_RUNTIME_DIR': '/run/user/1000/',
      }).single == '/run/user/1000/denial/gamepad.sock');
  expectTrue('path unset', gamepadSocketPaths(environment: {}).isEmpty);
  expectTrue('path empty', gamepadSocketPaths(environment: {
        'XDG_RUNTIME_DIR': '',
      }).isEmpty);
  final dl = gamepadStatusDeclareLine();
  expectTrue('declare line', dl.endsWith('\n') &&
      jsonEncode(jsonDecode(dl.trim())) == jsonEncode({
        'v': 1, 'type': 'declare', 'app': 'denial-status-plugins',
        'role': 'status', 'capabilities': [],
      }));
  expectTrue('backoff doubles/caps',
      nextReconnectBackoff(const Duration(milliseconds: 500), const Duration(seconds: 5)) == const Duration(seconds: 1) &&
      nextReconnectBackoff(const Duration(seconds: 2), const Duration(seconds: 5)) == const Duration(seconds: 4) &&
      nextReconnectBackoff(const Duration(seconds: 4), const Duration(seconds: 5)) == const Duration(seconds: 5) &&
      nextReconnectBackoff(const Duration(seconds: 5), const Duration(seconds: 5)) == const Duration(seconds: 5));
  final dir = await Directory.systemTemp.createTemp('gpuds');
  final sock = '${dir.path}/gamepad.sock';
  final srv = FakeServer(sock);
  await srv.start();
  final client = startClient([sock]);
  final ev = client.events;
  await waitUntil(() => srv.sockets.isNotEmpty && srv.lines[0].isNotEmpty);
  final d1 = jsonDecode(srv.lines[0][0]) as Map<String, dynamic>;
  expectTrue('declare exact', d1['v'] == 1 && d1['type'] == 'declare' &&
      d1['app'] == 'denial-status-plugins' && d1['role'] == 'status' &&
      d1['capabilities'] is List && (d1['capabilities'] as List).isEmpty, d1);
  await send(srv.sockets[0], '{"v":1,"type":"declared","ok":true,"id":1}\n');
  await Future<void>.delayed(const Duration(milliseconds: 60));
  expectTrue('declared alone no state', ev.isEmpty);
  await send(srv.sockets[0], 'not json\n');
  await Future<void>.delayed(const Duration(milliseconds: 60));
  expectTrue('malformed over open ignored', ev.isEmpty && srv.sockets.length == 1);
  await send(srv.sockets[0], stateLine(true, 'mk', ['ctrl', 'shift']));
  await waitEvent(ev, 0, (e) => e?.mode == GamepadMode.mouseKeyboard);
  expectTrue('socket mk latches', ev.last!.latches.containsAll(['ctrl', 'shift']));
  var n = ev.length;
  await send(srv.sockets[0], '{"v":1,"type":"event"}\n'
      '${stateLine(true, 'mk', ['ctrl', 'shift'])}');
  await Future<void>.delayed(const Duration(milliseconds: 60));
  expectTrue('event + duplicate ignored', ev.length == n);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'aware', [], version: 2));
  await waitEvent(ev, n, (e) => e == null);
  expectTrue('socket v2 -> null', ev.last == null);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'aware', []));
  await waitEvent(ev, n, (e) => e?.mode == GamepadMode.aware);
  expectTrue('socket aware', ev.last?.mode == GamepadMode.aware);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'mk', [], version: null));
  await waitEvent(ev, n, (e) => e == null);
  expectTrue('socket missing v -> null', ev.last == null);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'aware', []));
  await waitEvent(ev, n, (e) => e?.mode == GamepadMode.aware);
  n = ev.length;
  await send(srv.sockets[0], stateLine(false, 'mk', []));
  await waitEvent(ev, n, (e) => e == null);
  expectTrue('connected false -> null', ev.last == null);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'mk', [], includeConnected: false));
  await Future<void>.delayed(const Duration(milliseconds: 80));
  expectTrue('connected absent stays null', ev.length == n && ev.last == null);
  await send(srv.sockets[0], stateLine(true, 'passthrough', [], schema: 2));
  await Future<void>.delayed(const Duration(milliseconds: 80));
  expectTrue('schema 2 stays null', ev.last == null);
  await send(srv.sockets[0], stateLine(true, 'bogus', []));
  await Future<void>.delayed(const Duration(milliseconds: 80));
  expectTrue('unknown mode stays null', ev.last == null);
  final l16384 = paddedStateLine(16384, 'aware');
  final l16385 = paddedStateLine(16385, 'mk');
  expectTrue('boundary builder', l16384.length == 16384 && l16385.length == 16385);
  n = ev.length;
  await send(srv.sockets[0], '$l16384\n');
  await waitEvent(ev, n, (e) => e?.mode == GamepadMode.aware);
  expectTrue('line 16384 accepted', ev.last?.mode == GamepadMode.aware);
  n = ev.length;
  await send(srv.sockets[0], '$l16385\n');
  await Future<void>.delayed(const Duration(milliseconds: 80));
  expectTrue('line 16385 ignored', ev.length == n && ev.last?.mode == GamepadMode.aware);
  final huge = paddedStateLine(17 * 1024, 'mk');
  n = ev.length;
  await send(srv.sockets[0], '$huge\n');
  await Future<void>.delayed(const Duration(milliseconds: 100));
  expectTrue('oversized ignored, socket stays',
      ev.length == n && ev.last?.mode == GamepadMode.aware && srv.sockets.length == 1);
  n = ev.length;
  await send(srv.sockets[0], stateLine(true, 'mk', ['super']));
  await waitEvent(ev, n, (e) => e?.mode == GamepadMode.mouseKeyboard && e!.latches.contains('super'));
  expectTrue('recovers mk super', ev.last?.latches.contains('super') == true);
  final split = stateLine(true, 'passthrough', []);
  n = ev.length;
  await send(srv.sockets[0], split.substring(0, split.length ~/ 2));
  await Future<void>.delayed(const Duration(milliseconds: 30));
  await send(srv.sockets[0], '${split.substring(split.length ~/ 2)}\n');
  await waitEvent(ev, n, (e) => e?.mode == GamepadMode.passthrough);
  expectTrue('split chunk parsed', ev.last?.mode == GamepadMode.passthrough);
  n = ev.length;
  await srv.sockets[0].close();
  await waitEvent(ev, n, (e) => e == null);
  expectTrue('EOF -> null', ev.last == null);
  await waitUntil(() => srv.sockets.length >= 2 && srv.lines[1].isNotEmpty);
  expectTrue('reconnect declare role',
      (jsonDecode(srv.lines[1][0]) as Map<String, dynamic>)['role'] == 'status');
  await send(srv.sockets[1], '{"v":1,"type":"declared","ok":true,"id":2}\n'
      '${stateLine(true, 'aware', [])}');
  await waitEvent(ev, n + 1, (e) => e?.mode == GamepadMode.aware);
  expectTrue('reconnected aware', ev.last?.mode == GamepadMode.aware);
  await client.cancel();
  await srv.stop();
  final dir2 = await Directory.systemTemp.createTemp('gpuds2');
  final latePath = '${dir2.path}/late.sock';
  final lateClient = startClient([latePath],
      initialBackoff: const Duration(milliseconds: 20),
      maxBackoff: const Duration(seconds: 2));
  final lev = lateClient.events;
  await waitUntil(() => lev.isNotEmpty && lev.last == null);
  expectTrue('absent -> null', lev.last == null);
  await Future<void>.delayed(const Duration(milliseconds: 450));
  final lateSrv = FakeServer(latePath);
  await lateSrv.start();
  await waitUntil(() => lateSrv.sockets.isNotEmpty && lateSrv.lines[0].isNotEmpty);
  expectTrue('late server declare',
      (jsonDecode(lateSrv.lines[0][0]) as Map<String, dynamic>)['role'] == 'status');
  await send(lateSrv.sockets[0], '{"v":1,"type":"declared","ok":true,"id":1}\n'
      '${stateLine(true, 'aware', [])}');
  await waitEvent(lev, lev.length, (e) => e?.mode == GamepadMode.aware);
  expectTrue('late state aware', lev.last?.mode == GamepadMode.aware);
  final t0 = DateTime.now();
  await lateSrv.sockets[0].close();
  await waitUntil(() => lateSrv.sockets.length >= 2 && lateSrv.lines[1].isNotEmpty);
  expectTrue('backoff reset after state', DateTime.now().difference(t0).inMilliseconds < 600);
  await send(lateSrv.sockets[1], '{"v":1,"type":"declared","ok":true,"id":2}\n'
      '${stateLine(true, 'mk', ['alt'])}');
  await waitEvent(lev, lev.length, (e) => e?.mode == GamepadMode.mouseKeyboard);
  expectTrue('reset reconnect works', lev.last?.latches.contains('alt') == true);
  await lateClient.cancel();
  await waitUntil(() => lateSrv.done.isNotEmpty, timeout: const Duration(seconds: 2));
  expectTrue('cancel closes socket', lateSrv.done.isNotEmpty);
  await lateSrv.stop();
  await dir2.delete(recursive: true);
  await withFakeServer('gpuds3', (dir, s, path) async {
    final c = startClient([path]);
    await waitUntil(() => s.sockets.isNotEmpty && s.lines[0].isNotEmpty);
    await send(s.sockets[0], '{"v":1,"type":"declared","ok":false,"error":"forbidden"}\n');
    await waitUntil(() => c.events.isNotEmpty && c.events.last == null);
    expectTrue('declared ok:false -> null', c.events.last == null);
    await waitUntil(() => s.sockets.length >= 2 && s.lines[1].isNotEmpty);
    expectTrue('reconnects after rejected',
        (jsonDecode(s.lines[1][0]) as Map<String, dynamic>)['role'] == 'status');
    await send(s.sockets[1], '{"v":1,"type":"declared","ok":true,"id":2}\n'
        '${stateLine(true, 'passthrough', [])}');
    await waitEvent(c.events, c.events.length, (e) => e?.mode == GamepadMode.passthrough);
    expectTrue('rejected recovers', c.events.last?.mode == GamepadMode.passthrough);
    await c.cancel();
  });
  await withFakeServer('gpuds4', (dir, s, path) async {
    final c = startClient([path]);
    await waitUntil(() => s.sockets.isNotEmpty && s.lines[0].isNotEmpty);
    await s.sockets[0].close();
    await waitUntil(() => c.events.isNotEmpty && c.events.last == null);
    expectTrue('close before declare -> null', c.events.last == null);
    await waitUntil(() => s.sockets.length >= 2 && s.lines[1].isNotEmpty);
    await send(s.sockets[1], '{"v":1,"type":"declared","ok":true,"id":2}\n'
        '${stateLine(true, 'mk', ['ctrl'])}');
    await s.sockets[1].close();
    await waitUntil(() => c.events.any((e) =>
            e?.mode == GamepadMode.mouseKeyboard && e!.latches.contains('ctrl')) &&
        c.events.last == null);
    expectTrue('state then EOF: state then null',
        c.events.any((e) => e?.mode == GamepadMode.mouseKeyboard) &&
            c.events.last == null);
    await c.cancel();
  });
  final dir5 = await Directory.systemTemp.createTemp('gpuds5');
  final cancelPath = '${dir5.path}/cancel.sock';
  final cc = startClient([cancelPath]);
  await cc.cancel();
  final cs = FakeServer(cancelPath);
  await cs.start();
  await Future<void>.delayed(const Duration(milliseconds: 250));
  expectTrue('cancel during connect no retry',
      cs.sockets.isEmpty && cc.events.isEmpty);
  await cs.stop();
  await dir5.delete(recursive: true);
  final ee = <GamepadState?>[];
  final es = watchGamepadStatus(socketPaths: const []).listen(ee.add);
  await waitUntil(() => ee.isNotEmpty && ee.last == null);
  expectTrue('empty paths -> null', ee.last == null);
  await es.cancel();
  await withFakeServer('gpuds6', (dir, s, path) async {
    final c = startClient([path]);
    await waitUntil(() => s.sockets.isNotEmpty && s.lines[0].isNotEmpty);
    await send(s.sockets[0], '{"v":1,"type":"declared","ok":false,"error":"no"}\n'
        '${stateLine(true, 'mk', ['ctrl'])}');
    await waitUntil(() => c.events.isNotEmpty && c.events.last == null);
    await waitUntil(() => s.sockets.length >= 2 && s.lines[1].isNotEmpty);
    await Future<void>.delayed(const Duration(milliseconds: 80));
    expectTrue('same-chunk rejection ignores state',
        c.events.every((e) => e == null) && s.sockets.length >= 2, c.events);
    await c.cancel();
  });
  await withFakeServer('gpuds7', (dir, s, path) async {
    final c = startClient(['${dir.path}/missing.sock', path]);
    await waitUntil(() => s.sockets.isNotEmpty && s.lines[0].isNotEmpty);
    expectTrue('multi socket paths fallback',
        (jsonDecode(s.lines[0][0]) as Map<String, dynamic>)['role'] == 'status');
    await c.cancel();
  });
  print('TOTAL=$_total');
  print(_fails == 0 ? 'ALL OK' : 'FAILURES: $_fails');
  exit(_fails == 0 ? 0 : 1);
}
