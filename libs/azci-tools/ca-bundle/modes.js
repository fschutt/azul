// The modes of the files that node makes in a guest of azci. The node of the tool store is built with a C library whose chmod does nothing and says
// that it did, and whose open has no place for a mode: what npm, yarn or a build script made executable was not, and `sh` refused to start it. The
// program chmod, which every job has, sets them. A handle has no name to give to it: fchmod and FileHandle.chmod stay what they were, and so do the
// copies. Loaded by node.js, and with it by NODE_OPTIONS=--require, so child processes have it too. It prints nothing.
"use strict";
{
  const fs = require("fs");
  const { resolve } = require("path");
  const PROGRAM = "/bin/chmod";
  const MOST = 500; // files that one program gets
  const TOGETHER = 5; // milliseconds
  const number = (mode) => (typeof mode === "string" ? parseInt(mode, 8) : Number(mode)) & 0o7777;
  const named = (path) => resolve(path instanceof URL ? require("url").fileURLToPath(path) : String(path));
  const failed = (file, why) => {
    const code = fs.existsSync(file) ? "EPERM" : "ENOENT";
    const said = code === "ENOENT" ? "no such file or directory" : why || "operation not permitted";
    return Object.assign(new Error(`${code}: ${said}, chmod '${file}'`), { code, errno: code === "ENOENT" ? -2 : -1, syscall: "chmod", path: file });
  };

  // spawnSync and not spawn: a loop of this node that has nothing else to do can miss the end of a program that it has started
  const started = (mode, files) => {
    const { status, error } = require("child_process").spawnSync(PROGRAM, [mode.toString(8), ...files], { stdio: "ignore" });
    return error ? error.message : status === 0 ? null : "";
  };
  const now = (file, mode) => {
    const why = started(mode, [file]);
    if (why !== null) throw failed(file, why);
  };

  // what is asked for within a few milliseconds goes to one program for each mode
  let waiting = new Map();
  const go = () => {
    const modes = new Map();
    for (const [file, { mode, calls }] of waiting) modes.set(mode, [...(modes.get(mode) || []), [file, calls]]);
    waiting = new Map();
    for (const [mode, files] of modes) {
      for (let at = 0; at < files.length; at += MOST) {
        const part = files.slice(at, at + MOST);
        const why = started(mode, part.map(([file]) => file));
        for (const [file, calls] of part) {
          // one name that is not there makes the whole call fail, and the others are set all the same
          const error = why === null || (why === "" && fs.existsSync(file)) ? null : failed(file, why);
          for (const { done, fail } of calls) error ? fail(error) : done();
        }
      }
    }
  };
  const later = (file, mode) =>
    new Promise((done, fail) => {
      if (waiting.size === 0) setTimeout(go, TOGETHER);
      const { calls } = waiting.get(file) || { calls: [] };
      waiting.set(file, { mode, calls: [...calls, { done, fail }] });
    });

  const { chmod, chmodSync, open, openSync, writeFile, writeFileSync } = fs;
  const { chmod: chmodPromise, open: openPromise, writeFile: writeFilePromise } = fs.promises;
  fs.chmodSync = function (path, mode) {
    chmodSync.call(fs, path, mode);
    now(named(path), number(mode));
  };
  fs.chmod = function (path, mode, callback) {
    chmod.call(fs, path, mode, (error) => (error ? callback(error) : later(named(path), number(mode)).then(() => process.nextTick(callback, null), (why) => process.nextTick(callback, why))));
  };
  fs.promises.chmod = async function (path, mode) {
    await chmodPromise.call(fs.promises, path, mode);
    await later(named(path), number(mode));
  };

  // a new file with a mode that makes it executable. Every other mode is that of any new file
  const creates = (flags) => (typeof flags === "number" ? (flags & fs.constants.O_CREAT) !== 0 : /[wa]/.test(String(flags || "r")));
  const wanted = (path, flags, mode) => {
    if (mode === undefined || mode === null || typeof mode === "function" || (number(mode) & 0o111) === 0 || typeof path === "number" || !creates(flags)) return null;
    if (typeof path === "object" && !(path instanceof URL) && !Buffer.isBuffer(path)) return null;
    // by its whole name: the C library makes a name whole in one place for all threads, and an open that runs there meanwhile would get this one
    const file = named(path);
    return fs.existsSync(file) ? null : [file, number(mode) & ~(process.umask() || 0o022)];
  };
  const of = (options, flag = "w") => (options && typeof options === "object" ? [options.flag || flag, options.mode] : [flag, undefined]);
  fs.openSync = function (path, flags, mode) {
    const set = wanted(path, flags, mode);
    const handle = openSync.call(fs, path, flags, mode);
    if (set) now(...set);
    return handle;
  };
  fs.open = function (path, flags, mode, callback) {
    const set = wanted(path, flags, mode);
    if (!set) return open.apply(fs, arguments);
    open.call(fs, path, flags, mode, (error, handle) => (error ? callback(error) : later(...set).then(() => process.nextTick(callback, null, handle), (why) => process.nextTick(callback, why))));
  };
  fs.promises.open = async function (path, flags, mode) {
    const set = wanted(path, flags, mode);
    const handle = await openPromise.call(fs.promises, path, flags, mode);
    if (set) await later(...set);
    return handle;
  };
  fs.writeFileSync = function (path, data, options) {
    const set = wanted(path, ...of(options));
    writeFileSync.call(fs, path, data, options);
    if (set) now(...set);
  };
  fs.writeFile = function (path, data, options, callback) {
    const set = wanted(path, ...of(options));
    if (!set) return writeFile.apply(fs, arguments);
    writeFile.call(fs, path, data, options, (error) => (error ? callback(error) : later(...set).then(() => process.nextTick(callback, null), (why) => process.nextTick(callback, why))));
  };
  fs.promises.writeFile = async function (path, data, options) {
    const set = wanted(path, ...of(options));
    await writeFilePromise.call(fs.promises, path, data, options);
    if (set) await later(...set);
  };
  // `import { chmodSync } from "fs"` gets these too
  const { syncBuiltinESMExports } = require("module");
  if (typeof syncBuiltinESMExports === "function") syncBuiltinESMExports();
}
