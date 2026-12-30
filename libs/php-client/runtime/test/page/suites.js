// What is tested in a browser. Every suite gives a small object of numbers, or throws.
import { compile, Php, writePak } from "/js/php.js";
import { readCases, SETTINGS } from "/test/cases.js";
import { open } from "/test/line.js";

const text = (bytes) => new TextDecoder().decode(bytes);
const latin1 = (bytes) => {
  let all = "";
  for (let i = 0; i < bytes.length; i += 32768) all += String.fromCharCode(...bytes.subarray(i, i + 32768));
  return all;
};
const check = (what, got, want) => {
  if (got !== want) throw new Error(`${what}: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`);
};
const none = writePak({ "none.php": "" }, 1700000000);
const run = (php, code, more) => php.run({ script: "/app/t.php", files: { "/app/t.php": `<?php ${code}` }, ...more });
const median = (list) => list.toSorted((a, b) => a - b)[list.length >> 1];

export const suites = {
  /** From nothing to the first answer. The server sends php.wasm as Brotli; the page's own cache has it from the second time on. */
  async start({ waiting }) {
    const t0 = performance.now();
    const module = await compile(fetch("/php.wasm"));
    const t1 = performance.now();
    const php = await Php.start({ module, waiting, mounts: [{ at: "/app", pak: none }] });
    const t2 = performance.now();
    const answer = await run(php, "echo PHP_VERSION;");
    const t3 = performance.now();
    check("version", text(answer.body), "8.3.38");
    return { waiting: php.waiting, compile: t1 - t0, start: t2 - t1, first: t3 - t2, all: t3 - t0 };
  },

  /** The small scripts against what the native PHP printed. */
  async scripts({ waiting }) {
    const [{ output, version }, sources] = await Promise.all([fetch("/test/expected.json").then((r) => r.json()), fetch("/test/scripts.json").then((r) => r.json())]);
    const php = await Php.start({ module: fetch("/php.wasm"), waiting, ini: SETTINGS, mounts: [{ at: "/app", pak: none }] });
    const cases = Object.assign({}, ...sources.map(readCases));
    const wrong = [];
    for (const [name, code] of Object.entries(cases)) {
      const answer = await php.run({ script: "/app/t.php", files: { "/app/t.php": code } });
      if (answer.stopped || latin1(answer.body) !== output[name]) wrong.push(name);
    }
    if (Object.keys(cases).length !== Object.keys(output).length) throw new Error("scripts and expected.json do not fit");
    if (wrong.length) throw new Error(`differ from PHP ${version}: ${wrong.join(", ")}`);
    return { waiting: php.waiting, scripts: Object.keys(cases).length };
  },

  /** A crash and every limit end one request, and the next one works. */
  async crash({ waiting }) {
    const php = await Php.start({ module: fetch("/php.wasm"), waiting, open, limits: { seconds: 2, bodyBytes: 1e6 }, mounts: [{ at: "/app", pak: none }] });
    const fine = async (after) => check(`after ${after}`, text((await run(php, "echo 'fine', $n ?? 0;")).body), "fine0");
    const stops = async (what, code, stopped) => {
      const answer = await run(php, code);
      check(what, answer.stopped?.code, stopped);
      check(what, answer.status, 500);
      await fine(what);
    };
    await stops("too deep for the browser's own stack", `class Node { public $next; } $first = $node = new Node; for ($i = 0; $i < 60000; $i++) { $node->next = new Node; $node = $node->next; }
      ini_set('memory_limit', -1); echo strlen(serialize($first)), strlen(var_export($first, true));`, "crash");
    await stops("time", "ini_set('max_execution_time', 0); while (true);", "time");
    await stops("too much output", "while (true) { echo str_repeat('x', 65536); flush(); }", "body");
    const limit = await run(php, "ini_set('memory_limit', '16M'); $a = str_repeat('x', 40000000);");
    check("memory limit", limit.status, 500);
    check("memory limit is PHP's own", limit.log.includes("Allowed memory size of 16777216 bytes exhausted"), true);
    await fine("the memory limit");
    const second = await run(php, "set_time_limit(1); while (true);");
    check("time limit is PHP's own", second.log.includes("Maximum execution time of 1 second exceeded"), true);
    await fine("the time limit");
    return { waiting: php.waiting };
  },

  /** Files that were compiled at the start run as they do without it: a class is there before its line, and two files may declare one name. */
  async ahead({ waiting }) {
    const pak = writePak({
      "plugin.php": "<?php require __DIR__ . '/child.php'; class Base { const NAME = 'base'; } echo Child::NAME;",
      "child.php": "<?php class Child extends Base {}",
      "other.php": "<?php class Base { const NAME = 'other'; } echo Base::NAME;",
      "broken.php": "<?php class {",
    }, 1700000000);
    const start = (compile) => Php.start({ module: fetch("/php.wasm"), waiting, mounts: [{ at: "/app", pak }], compile });
    const [php, plain] = [await start(["/app/plugin.php", "/app/child.php", "/app/other.php", "/app/broken.php"]), await start([])];
    check("compiled", php.compiled, 3);
    for (const [name, wanted] of [["plugin", "base"], ["other", "other"]]) {
      for (const [how, one] of [["ahead", php], ["not ahead", plain]]) check(`${name}, ${how}`, text((await one.run({ script: `/app/${name}.php` })).body), wanted);
    }
    return { waiting: php.waiting };
  },

  /** 300 requests: the memory stays where the largest one left it, and nothing is found of the one before. */
  async many({ waiting }) {
    const php = await Php.start({ module: fetch("/php.wasm"), waiting, mounts: [{ at: "/app", pak: none }] });
    const traces = `static $s = 0; $GLOBALS['g'] ??= 0; $GLOBALS['g']++; $s++; echo $s, $g, defined('LEFT') ? 'D' : '', function_exists('left') ? 'F' : '', class_exists('Left') ? 'C' : '',
      getenv('LEFT') ?: '', ini_get('precision'), file_exists('/tmp/left') ? 'T' : '', date_default_timezone_get(), mb_internal_encoding(), session_id(), $_COOKIE['c'] ?? '', $_GET['q'] ?? '',
      in_array('left', stream_get_wrappers()) ? 'W' : '', count(spl_autoload_functions()), error_get_last() ? 'E' : '', gc_enabled() ? '' : 'G', setlocale(LC_ALL, 0), umask(), getcwd(), mt_getrandmax();`;
    const leave = `define('LEFT', 1); function left() {} class Left { static $x = 1; } putenv('LEFT=1'); ini_set('precision', 3); file_put_contents('/tmp/left', $_GET['q']); date_default_timezone_set('Asia/Tokyo');
      mb_internal_encoding('SJIS'); session_start(); $_SESSION['secret'] = $_GET['q']; stream_wrapper_register('left', 'Left'); spl_autoload_register(fn() => 0); @trigger_error('x'); gc_disable(); setlocale(LC_ALL, 'de_DE'); umask(0); chdir('/tmp');
      $big = array_fill(0, 200000, $_GET['q']); mt_srand(5);`;
    const first = text((await run(php, traces)).body);
    const seeds = new Set();
    let bytes = 0;
    const times = [];
    for (let i = 0; i < 300; i++) {
      const answer = await run(php, leave, { url: `https://a.example/?q=secret${i}`, headers: { cookie: `c=cookie${i}` } });
      check("leaving traces", answer.log + (answer.stopped?.message ?? ""), "");
      const t = performance.now();
      const clean = await run(php, `${traces} echo '|', mt_rand();`);
      times.push(performance.now() - t);
      const [found, seed] = text(clean.body).split("|");
      check(`traces after request ${i}`, found, first);
      seeds.add(seed);
      if (i === 5) bytes = php.free[0].memory.buffer.byteLength;
    }
    check("memory after 300 requests", php.free[0].memory.buffer.byteLength, bytes);
    if (seeds.size < 290) throw new Error(`only ${seeds.size} different random numbers`);
    const m = php.free[0];
    m.restore(php.state);
    const all = new Uint8Array(m.memory.buffer);
    let differ = 0;
    for (let i = 0; i < all.length; i++) if (all[i] !== (php.state.bytes[i] ?? 0)) differ++;
    check("bytes that differ after restore()", differ, 0);
    return { waiting: php.waiting, memory: bytes, state: php.state.bytes.length, request: median(times) };
  },

  /** Connections of PHP: an echo, one that closes in the middle, one that says nothing, a refusal, a datagram, a mail. */
  async streams({ waiting }) {
    const php = await Php.start({ module: fetch("/php.wasm"), waiting, open, ini: { display_errors: 1, html_errors: 0, log_errors: 0, output_buffering: 0 }, mounts: [{ at: "/app", pak: none }] });
    const expect = async (what, code, want) => {
      const answer = await run(php, code);
      check(what, text(answer.body) + (answer.stopped?.message ?? ""), want);
      return answer;
    };
    await expect("echo", `$f = fsockopen('echo.test', 7, $no, $text, 5); fwrite($f, "one\\ntwo\\n"); echo fgets($f), fgets($f); fwrite($f, str_repeat('x', 200000)); $n = 0; while ($n < 200000) $n += strlen(fread($f, 65536)); echo $n; fclose($f);`, "one\ntwo\n200000");
    await expect("two at once", `$a = stream_socket_client('tcp://echo.test:7'); $b = stream_socket_client('tcp://echo.test:7'); fwrite($a, "A\\n"); fwrite($b, "B\\n"); echo fgets($b), fgets($a);`, "B\nA\n");
    await expect("closes in the middle", `$f = fsockopen('half.test', 7); fwrite($f, "x"); echo stream_get_contents($f), feof($f) ? 'end' : 'open';`, "half an endend");
    await expect("silent", `$f = fsockopen('silent.test', 7); fwrite($f, "x"); stream_set_timeout($f, 0, 200000); var_dump(fgets($f)); echo stream_get_meta_data($f)['timed_out'] ? 'late' : 'no';`, "bool(false)\nlate");
    await expect("refused", `var_dump(@fsockopen('other.test', 80, $no, $text), $no, $text);`, "bool(false)\nint(111)\nstring(34) \"other.test:80 is not in the list\"\n".replace("string(34)", `string(${"other.test:80 is not in the list".length})`));
    await expect("no TLS and no unix socket", `var_dump(@stream_socket_client('ssl://echo.test:7'), @stream_socket_client('unix:///tmp/s'));`, "bool(false)\nbool(false)\n");
    await expect("datagram", `$f = stream_socket_client('udp://echo.test:7'); fwrite($f, 'ping'); echo fread($f, 100);`, "ping");
    await expect("mail", `var_dump(mail('self', 'Größe', "text\\n", 'Reply-To: a@b.example'), mail('stranger@c.example', 's', 'b'));`, "\nWarning: mail(): The mail was not sent: not this address in /app/t.php on line 1\nbool(true)\nbool(false)\n");
    const t = performance.now();
    await expect("sleep", `usleep(300000); echo 'up';`, "up");
    if (php.waiting === "jspi" && performance.now() - t < 280) throw new Error("usleep() did not wait");
    await expect("no database", `mysqli_report(MYSQLI_REPORT_OFF); $m = @new mysqli('nodb', 'u', 'p'); echo $m->connect_errno, $m->connect_error;`, "2002no database here");
    return { waiting: php.waiting };
  },

  /** WordPress: its front page through the line to a real MariaDB. */
  async wordpress({ waiting, times = 6 }) {
    const [pak, files] = await Promise.all([fetch("/wp.pak").then((r) => r.arrayBuffer()), fetch("/wp-files.txt").then((r) => r.text())]);
    const t0 = performance.now();
    const module = await compile(fetch("/php.wasm"));
    const t1 = performance.now();
    const php = await Php.start({ module, waiting, open, mounts: [{ at: "/app", pak }], compile: files.trim().split("\n") });
    const t2 = performance.now();
    const own = [];
    const waited = [];
    let answer;
    for (let i = 0; i < times; i++) {
      answer = await php.run({ url: "http://wp.test/", script: "/app/index.php" });
      check("status", `${answer.status} ${answer.stopped?.message ?? ""}`, "200 ");
      check("posts", text(answer.body).includes("Beitrag 50"), true);
      own.push(answer.ms - answer.waited);
      waited.push(answer.waited);
    }
    return { waiting: php.waiting, module: t1 - t0, start: t2 - t1, compiled: php.compiled, first: own[0], own: median(own), waited: median(waited), runs: answer.runs, html: answer.body.length, memory: php.free[0].memory.buffer.byteLength };
  },
};
