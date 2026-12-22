'use strict';
// Starts the program of a JavaScript action in the guest of AzCI: `node action_start.js CALL.json`.
//
// CALL.json: { main, env, secrets, platform, arch }. The environment of the action is exactly `env`, and the variables that name the certificate
// of the door of the job. A value may hold the name of a
// secret between the characters U+0001 and U+0002; the values of the secrets come over the standard input, as `NAME='value'` lines, and are
// in no file. A secret that `env` does not name is not handed on.
//
// The commands an action prints (`::set-output name=x::y`) are carried out here, so that a masked value leaves this process masked. A program
// that the action starts and that is not in the guest is noted beside CALL.json, whatever the action makes of the error.
const fs = require('fs');
const path = require('path');
const os = require('os');

const call = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const beside = path.dirname(process.argv[2]);

/** The `NAME='value'` lines of a shell, where `'\''` is a quote inside a value. */
function readExports(text) {
  const values = Object.create(null);
  let at = 0;
  while (at < text.length) {
    const equals = text.indexOf('=', at);
    if (equals < 0) break;
    const name = text.slice(at, equals).trim();
    at = equals + 1;
    let value = '';
    while (at < text.length && text[at] !== '\n') {
      if (text[at] === "'") {
        const end = text.indexOf("'", at + 1);
        if (end < 0) throw new Error('the secrets of the step did not arrive whole');
        value += text.slice(at + 1, end);
        at = end + 1;
      } else if (text[at] === '\\') {
        value += text[at + 1] || '';
        at += 2;
      } else {
        value += text[at];
        at += 1;
      }
    }
    at += 1;
    values[name] = value;
  }
  return values;
}

const secrets = call.secrets ? readExports(fs.readFileSync(0, 'utf8')) : Object.create(null);
const masks = [];

function addMask(value) {
  for (const line of String(value).split(/\r?\n/)) {
    if (line.length > 2 && !masks.includes(line)) masks.push(line);
  }
  masks.sort((a, b) => b.length - a.length);
}

for (const name of Object.keys(secrets)) addMask(secrets[name]);

function filled(text) {
  return text.replace(/\u0001([A-Za-z0-9_]+)\u0002/g, (_, name) => {
    if (!(name in secrets)) throw new Error('the secret ' + name + ' did not arrive');
    return secrets[name];
  });
}

// the certificate authorities of this job (guest_ca.rs): node and its libraries look for them when they first need them, and so do the programs that
// the action starts. What the job sets itself stays, and NODE_OPTIONS is a list.
const trusted = Object.entries(process.env).filter(([, value]) => value.includes('/etc/ssl/'));
for (const name of Object.keys(process.env)) delete process.env[name];
for (const [name, value] of trusted) process.env[name] = value;
for (const name of Object.keys(call.env)) {
  const before = name === 'NODE_OPTIONS' && process.env[name];
  process.env[name] = filled(call.env[name]) + (before ? ' ' + before : '');
}
// the script that took node's own list away ran before the variables of the job were there
const authorities = '/etc/ssl/azci/node.js';
if (call.env.NODE_EXTRA_CA_CERTS && fs.existsSync(authorities)) {
  delete require.cache[require.resolve(authorities)];
  require(authorities);
}

// the programs of this lane are the ones of a Linux machine; the engine calls itself wasi
Object.defineProperty(process, 'platform', { value: call.platform, enumerable: true, configurable: true });
Object.defineProperty(process, 'arch', { value: call.arch, enumerable: true, configurable: true });
os.platform = () => call.platform;
os.arch = () => call.arch;
os.type = () => 'Linux';
if (call.env.HOME) os.homedir = () => process.env.HOME;
if (call.env.RUNNER_TEMP) os.tmpdir = () => process.env.TMPDIR || '/tmp';

let failed = false;
let stopped = null;

function hide(text) {
  let out = text;
  for (const mask of masks) out = out.split(mask).join('***');
  return out;
}

function unescapeData(text) {
  return text.replace(/%0D/g, '\r').replace(/%0A/g, '\n').replace(/%25/g, '%');
}

function unescapeProperty(text) {
  return unescapeData(text.replace(/%3A/g, ':').replace(/%2C/g, ','));
}

function properties(text) {
  const found = Object.create(null);
  for (const pair of text.split(',')) {
    const equals = pair.indexOf('=');
    if (equals > 0) found[pair.slice(0, equals).trim()] = unescapeProperty(pair.slice(equals + 1));
  }
  return found;
}

let marks = 0;

/** Adds `name` with its value to one of the files that a step writes (GITHUB_OUTPUT, GITHUB_STATE). */
function note(variable, name, value) {
  const file = process.env[variable];
  if (!file || !name) throw new Error('there is no ' + variable + ' for ' + name);
  marks += 1;
  let mark = 'azci-end-' + process.pid + '-' + marks;
  while (value.includes(mark)) mark += 'x';
  fs.appendFileSync(file, name + '<<' + mark + '\n' + value + '\n' + mark + '\n');
}

/** Carries out the command in a line: the text to print in its place, or null when the line is no command of these. */
function command(line) {
  const text = line.trimStart();
  if (!text.startsWith('::')) return null;
  if (stopped !== null) {
    if (text.trimEnd() === '::' + stopped + '::') {
      stopped = null;
      return '';
    }
    return null;
  }
  const end = text.indexOf('::', 2);
  if (end < 0) return null;
  const head = text.slice(2, end);
  const value = unescapeData(text.slice(end + 2).replace(/\r$/, ''));
  const space = head.indexOf(' ');
  const word = (space < 0 ? head : head.slice(0, space)).toLowerCase();
  const given = properties(space < 0 ? '' : head.slice(space + 1));
  switch (word) {
    case 'add-mask':
      addMask(value);
      // the later steps blank it too
      if (value.trim()) fs.appendFileSync(path.join(beside, 'masks'), JSON.stringify(value) + '\n');
      return '';
    case 'set-output':
      note('GITHUB_OUTPUT', given.name, value);
      return '';
    case 'save-state':
      note('GITHUB_STATE', given.name, value);
      return '';
    case 'add-path':
      fs.appendFileSync(process.env.GITHUB_PATH, value + '\n');
      return '';
    case 'set-env':
      failed = true;
      return '::error::The command set-env is switched off, as on GitHub: write to the file GITHUB_ENV.\n';
    case 'stop-commands':
      stopped = value;
      return '';
    default:
      return null;
  }
}

/** The output of the action, line by line: a line that is cut in two is held until it is whole, so that no mask is missed. */
function through(stream, fd) {
  const write = stream.write.bind(stream);
  const { StringDecoder } = require('string_decoder');
  const decoder = new StringDecoder('utf8');
  let held = '';
  const judge = (line) => {
    let text = null;
    try {
      text = fd === 1 ? command(line.replace(/\n$/, '')) : null;
    } catch (why) {
      failed = true;
      text = '::error::' + hide(String(why && why.message)) + '\n';
    }
    return text === null ? hide(line) : text;
  };
  stream.write = (chunk, encoding, done) => {
    if (typeof encoding === 'function') {
      done = encoding;
      encoding = undefined;
    }
    held += typeof chunk === 'string' ? (encoding && encoding !== 'utf8' && encoding !== 'utf-8' ? decoder.write(Buffer.from(chunk, encoding)) : chunk) : decoder.write(Buffer.from(chunk));
    const last = held.lastIndexOf('\n');
    if (last < 0) {
      if (done) process.nextTick(done);
      return true;
    }
    const whole = held.slice(0, last + 1);
    held = held.slice(last + 1);
    const out = whole.match(/[^\n]*\n/g).map(judge).join('');
    if (out === '') {
      if (done) process.nextTick(done);
      return true;
    }
    return write(out, 'utf8', done);
  };
  return () => {
    const rest = held + decoder.end();
    held = '';
    if (rest) {
      try {
        fs.writeSync(fd, judge(rest));
      } catch (_) {
        // the other end is gone
      }
    }
  };
}

const flushOut = through(process.stdout, 1);
const flushErr = through(process.stderr, 2);
let loaded = false;
const exit = process.exit;
process.exit = (code) => {
  // the program ends itself: it did not get stuck while it was loaded
  loaded = true;
  return exit.call(process, code);
};

process.on('exit', (code) => {
  flushOut();
  flushErr();
  // the program ended while its own file was still being loaded
  if (!loaded && code === 0) process.exitCode = 13;
  if (failed && code === 0) process.exitCode = 1;
});

const childProcess = require('child_process');

function noteMissing(program) {
  try {
    fs.appendFileSync(path.join(beside, 'missing-programs'), String(program).replace(/\s+/g, ' ') + '\n');
  } catch (_) {
    // the folder of the job is gone: the step fails anyway
  }
}

/** The program of a child, and the command behind it when it is a shell. */
function started(options) {
  const words = (options && options.args) || [];
  const at = words.indexOf('-c');
  return at >= 0 && words[at + 1] ? words[at + 1] : options && options.file;
}

// the toolkit of GitHub looks for a program before it starts it, and an action can go on after that error
const ALook = /^Unable to locate executable file: ([^\s.]\S*)/;
const PlainError = Error;
globalThis.Error = new Proxy(PlainError, {
  construct(target, given, made) {
    const found = ALook.exec(String(given[0]));
    if (found) noteMissing(found[1].replace(/\.$/, ''));
    return Reflect.construct(target, given, made);
  },
});

const startChild = childProcess.ChildProcess.prototype.spawn;
childProcess.ChildProcess.prototype.spawn = function (options) {
  const emit = this.emit;
  // not a listener: an error that nobody handles still ends the action
  this.emit = function (name, why) {
    if (name === 'error' && why && why.code === 'ENOENT') noteMissing(options && options.file);
    // a shell says 127 for a program that is not there
    if (name === 'exit' && why === 127) noteMissing(started(options));
    return emit.apply(this, arguments);
  };
  return startChild.apply(this, arguments);
};

const startAndWait = childProcess.spawnSync;
childProcess.spawnSync = function (file) {
  const ended = startAndWait.apply(this, arguments);
  if ((ended.error && ended.error.code === 'ENOENT') || ended.status === 127) noteMissing(file);
  return ended;
};

for (const name of ['execFileSync', 'execSync']) {
  const start = childProcess[name];
  childProcess[name] = function (file) {
    try {
      return start.apply(this, arguments);
    } catch (why) {
      // a shell says 127 for a program that is not there
      if (why && (why.code === 'ENOENT' || why.status === 127)) noteMissing(file);
      throw why;
    }
  };
}
require('module').syncBuiltinESMExports();

function isModule(file) {
  if (file.endsWith('.mjs')) return true;
  if (file.endsWith('.cjs')) return false;
  for (let folder = path.dirname(file); ; folder = path.dirname(folder)) {
    try {
      return JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8')).type === 'module';
    } catch (why) {
      if (why.code !== 'ENOENT') return false;
    }
    if (path.dirname(folder) === folder) return false;
  }
}

process.argv = [process.argv[0], call.main];
if (isModule(call.main)) {
  import(require('url').pathToFileURL(call.main).href).then(
    () => {
      loaded = true;
    },
    (why) => {
      loaded = true;
      console.error(why);
      process.exit(1);
    },
  );
} else {
  loaded = true;
  require('module')._load(call.main, null, true);
}
