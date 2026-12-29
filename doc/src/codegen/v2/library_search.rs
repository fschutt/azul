//! Where a binding that opens libazul itself looks for the file: one order for all of them.
//!
//! 1. What the person names: the folder in `AZ_LIB_DIR` (and `AZ_LIB` in Node, `AZ_DYLIB` in OCaml, the argument of `LoadLibrary` in Go).
//! 2. The folder of the program, or of the binding's own file. A build tool that starts what it has just built keeps the program in a folder of
//!    its own (`go run`, `dotnet run`, `dune exec`); then the folder of the project counts as well.
//! 3. The folders of the system.
//!
//! Never the folder in which the person happens to stand. Example: a program is installed, and somebody starts it inside an unpacked archive with
//! holiday pictures and a `libazul.so` between them. That file is code of whoever made the archive.
//!
//! A name without a folder is looked up by the system, and macOS and Windows look into the current folder too. So only Linux gets the bare name; on
//! the other two the folders of step 3 are written out.

use super::generator::CodeBuilder;

/// Where Homebrew (Apple Silicon, Intel) and `make install` put a library on macOS.
pub const MACOS_LIB_DIRS: [&str; 2] = ["/opt/homebrew/lib", "/usr/local/lib"];

fn quoted(dirs: &[&str], quote: char, between: &str) -> String {
    let quoted: Vec<String> = dirs.iter().map(|dir| format!("{quote}{dir}{quote}")).collect();
    quoted.join(between)
}

fn emit(b: &mut CodeBuilder, text: &str) {
    for line in text.lines() {
        if line.is_empty() {
            b.blank();
        } else {
            b.line(line);
        }
    }
}

/// `libraryDirs()` of the Go package. The file imports `os`, `path/filepath`, `runtime` and `strings`.
pub fn go_library_dirs(b: &mut CodeBuilder) {
    emit(b, &GO.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const GO: &str = r#"// libraryDirs lists the folders in which LoadLibrary("") looks, in this order:
// the one that AZ_LIB_DIR names, the one of the running program, those of the
// system. The current folder is not one of them: a file that lies there by
// chance would run with the rights of the person.
func libraryDirs() []string {
    var dirs []string
    add := func(list ...string) {
        for _, dir := range list {
            if dir != "" {
                dirs = append(dirs, dir)
            }
        }
    }
    add(os.Getenv("AZ_LIB_DIR"))
    if exe, err := os.Executable(); err == nil {
        dir := filepath.Dir(exe)
        add(dir)
        for _, part := range strings.Split(filepath.ToSlash(dir), "/") {
            // `go run` keeps the program in a folder of its own and starts it
            // in the one of the source.
            if strings.HasPrefix(part, "go-build") {
                if source, err := os.Getwd(); err == nil {
                    add(source)
                }
                break
            }
        }
    }
    switch runtime.GOOS {
    case "darwin", "ios":
        add(filepath.SplitList(os.Getenv("DYLD_LIBRARY_PATH"))...)
        add({MACOS})
    case "windows":
        for _, dir := range filepath.SplitList(os.Getenv("PATH")) {
            if filepath.IsAbs(dir) {
                add(dir)
            }
        }
    }
    return dirs
}
"#;

/// The `DllImport` resolver of `Azul.cs`, which the PowerShell module embeds too: members of the class with the constant `DllName`.
pub fn csharp_resolver(b: &mut CodeBuilder) {
    emit(b, &CSHARP.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const CSHARP: &str = r#"[global::System.Runtime.CompilerServices.ModuleInitializer]
internal static void _RegisterAzulResolver()
{
    global::System.Runtime.InteropServices.NativeLibrary.SetDllImportResolver(typeof(NativeMethods).Assembly, _ResolveAzul);
}

private static global::System.IntPtr _ResolveAzul(string name, global::System.Reflection.Assembly assembly, global::System.Runtime.InteropServices.DllImportSearchPath? searchPath)
{
    if (name != DllName) return global::System.IntPtr.Zero;
    bool windows = global::System.Runtime.InteropServices.RuntimeInformation.IsOSPlatform(global::System.Runtime.InteropServices.OSPlatform.Windows);
    bool macos = global::System.Runtime.InteropServices.RuntimeInformation.IsOSPlatform(global::System.Runtime.InteropServices.OSPlatform.OSX);
    string file = windows ? "azul.dll" : macos ? "libazul.dylib" : "libazul.so";
    foreach (var dir in _AzulLibraryDirs(windows, macos))
    {
        if (string.IsNullOrEmpty(dir)) continue;
        var candidate = global::System.IO.Path.Combine(dir, file);
        if (global::System.IO.File.Exists(candidate) && global::System.Runtime.InteropServices.NativeLibrary.TryLoad(candidate, out var handle)) return handle;
    }
    // A name without a folder: Windows and macOS would look into the current folder too, where a file that lies there by chance would run with the
    // rights of the person. The other systems do not.
    if (windows || macos) throw new global::System.DllNotFoundException(file + " was not found. Put it next to the program, or name its folder in AZ_LIB_DIR.");
    return global::System.Runtime.InteropServices.NativeLibrary.TryLoad(DllName, assembly, searchPath, out var system) ? system : global::System.IntPtr.Zero;
}

// The folders in which the library is looked for: the one that AZ_LIB_DIR names, the one of the program, those of the system.
private static global::System.Collections.Generic.IEnumerable<string> _AzulLibraryDirs(bool windows, bool macos)
{
    yield return global::System.Environment.GetEnvironmentVariable("AZ_LIB_DIR") ?? "";
    yield return global::System.AppContext.BaseDirectory;
    // `dotnet run` starts <project>/bin/Debug/net8.0/<program>: the folder of the project counts too.
    for (var dir = new global::System.IO.DirectoryInfo(global::System.AppContext.BaseDirectory); dir != null; dir = dir.Parent)
    {
        if (dir.Name != "bin" || dir.Parent == null) continue;
        var projects = dir.Parent.GetFiles("*.csproj", new global::System.IO.EnumerationOptions { IgnoreInaccessible = true });
        if (projects.Length > 0) yield return dir.Parent.FullName;
        break;
    }
    // The folders of the NuGet package (runtimes/<rid>/native).
    var packages = global::System.AppContext.GetData("NATIVE_DLL_SEARCH_DIRECTORIES") as string ?? "";
    foreach (var dir in packages.Split(global::System.IO.Path.PathSeparator)) yield return dir;
    if (macos)
    {
        var named = global::System.Environment.GetEnvironmentVariable("DYLD_LIBRARY_PATH") ?? "";
        foreach (var dir in named.Split(global::System.IO.Path.PathSeparator)) yield return dir;
        foreach (var dir in new[] { {MACOS} }) yield return dir;
    }
    if (windows)
    {
        var path = global::System.Environment.GetEnvironmentVariable("PATH") ?? "";
        foreach (var dir in path.Split(global::System.IO.Path.PathSeparator))
        {
            if (global::System.IO.Path.IsPathFullyQualified(dir)) yield return dir;
        }
    }
}
"#;

/// `DLL_NAME` of `azul.js` for Node, Bun and Deno: the path of the library, or its bare name on Linux.
pub fn node_dll_name(b: &mut CodeBuilder) {
    emit(b, &NODE.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '\'', ", ")));
}

const NODE: &str = r#"function _platform() {
  if (typeof process !== 'undefined' && process.platform) return process.platform;
  const os = typeof globalThis.Deno !== 'undefined' ? globalThis.Deno.build.os : '';
  return os === 'windows' ? 'win32' : os === 'darwin' ? 'darwin' : 'linux';
}

function _libFileExists(p) {
  try {
    if (typeof require === 'function') return require('fs').existsSync(p);
    if (typeof globalThis.Deno !== 'undefined') { globalThis.Deno.statSync(p); return true; }
  } catch (_e) { /* unreadable or missing: the next folder */ }
  return false;
}

// The folders of the system. (macOS and Windows would look for a name without a folder in
// the current folder too.)
function _systemLibDirs(os, env) {
  if (os === 'darwin') {
    return (env.DYLD_LIBRARY_PATH || '').split(':').filter((dir) => dir !== '').concat([{MACOS}]);
  }
  if (os === 'win32') {
    return (env.PATH || env.Path || '').split(';').filter((dir) => /^(?:[A-Za-z]:[\\/]|\\\\)/.test(dir));
  }
  return [];
}

function _resolveDllPath(os, env) {
  // 1) AZ_LIB: the path of the library file. Used as it is.
  if (env.AZ_LIB) return env.AZ_LIB;
  const fileName = os === 'win32' ? 'azul.dll' : os === 'darwin' ? 'libazul.dylib' : 'libazul.so';
  const dirs = [];
  // 2) The folder of this azul.js.
  if (typeof __dirname !== 'undefined') dirs.push(__dirname);
  // 3) AZ_LIB_DIR: the folder that holds the library.
  if (env.AZ_LIB_DIR) dirs.push(env.AZ_LIB_DIR);
  // 4) The folders of the system. The current folder is not looked into: a file that lies
  //    there by chance would run with the rights of the person.
  for (const dir of dirs.concat(_systemLibDirs(os, env))) {
    if (_libFileExists(dir + '/' + fileName)) return dir + '/' + fileName;
  }
  if (os === 'darwin' || os === 'win32') {
    throw new Error('azul: ' + fileName + ' was not found. Put it next to azul.js, or name its folder in AZ_LIB_DIR.');
  }
  return fileName;
}

const DLL_NAME = _resolveDllPath(_platform(), (typeof process !== 'undefined' && process.env) ? process.env : {});
"#;

/// `candidates` of the OCaml loader: the paths that `Dl.dlopen` is given, in order.
pub fn ocaml_candidates(b: &mut CodeBuilder) {
    emit(b, &OCAML.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', "; ")));
}

const OCAML: &str = r#"(* The files that are tried, in this order: the one that AZ_DYLIB names, the
   one in the folder that AZ_LIB_DIR names, next to the program, in the
   folders of the system. The current folder is not one of them: a file that
   lies there by chance would run with the rights of the person. Windows and
   macOS would look there for a name without a folder, so only the other
   systems get one. *)
let candidates () =
  let env name = Option.value (Sys.getenv_opt name) ~default:"" in
  let filled = List.filter (fun dir -> dir <> "") in
  let windows = Sys.win32 || Sys.cygwin in
  let macos = Sys.unix && Sys.file_exists "/System/Library/CoreServices" in
  let file =
    if windows then "azul.dll" else if macos then "libazul.dylib" else "libazul.so" in
  let program = Filename.dirname Sys.executable_name in
  (* `dune exec` starts <project>/_build/default/<program>: the folder of the
     project counts too *)
  let rec project dir =
    let up = Filename.dirname dir in
    if up = dir then []
    else if Filename.basename dir = "_build" then [up]
    else project up in
  let beside =
    if Filename.is_relative program then [] else program :: project program in
  let system =
    if windows then
      List.filter (fun dir -> not (Filename.is_relative dir))
        (filled (String.split_on_char ';' (env "PATH")))
    else if macos then
      filled (String.split_on_char ':' (env "DYLD_LIBRARY_PATH"))
      @ [{MACOS}]
    else [] in
  match env "AZ_DYLIB" with
  | "" ->
    List.map (fun dir -> Filename.concat dir file)
      (filled [env "AZ_LIB_DIR"] @ beside @ system)
    @ (if windows || macos then [] else [file])
  | path -> [path]
"#;

/// `__az_open()` of `azul.lua`: gives what `ffi.load` gives.
pub fn lua_open(b: &mut CodeBuilder) {
    emit(b, &LUA.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '\'', ", ")));
}

const LUA: &str = r#"-- Opens libazul from the folder that AZ_LIB_DIR names, from the one of this
-- azul.lua, or from those of the system. The current folder is not looked into:
-- a file that lies there by chance would run with the rights of the person.
-- (Windows and macOS would look there for a name without a folder.)
local function __az_open()
    local windows, macos = ffi.os == 'Windows', ffi.os == 'OSX'
    local file = windows and 'azul.dll' or macos and 'libazul.dylib' or 'libazul.so'
    local dirs = { os.getenv('AZ_LIB_DIR') or '' }
    local here = debug.getinfo(1, 'S').source:match('^@(.*)$')
    if here then
        dirs[#dirs + 1] = here:match('^(.*)[/\\]') or '.'
    end
    if macos then
        for dir in (os.getenv('DYLD_LIBRARY_PATH') or ''):gmatch('[^:]+') do
            dirs[#dirs + 1] = dir
        end
        for _, dir in ipairs({ {MACOS} }) do
            dirs[#dirs + 1] = dir
        end
    elseif windows then
        for dir in (os.getenv('PATH') or ''):gmatch('[^;]+') do
            if dir:find('^%a:[/\\]') or dir:find('^\\\\') then
                dirs[#dirs + 1] = dir
            end
        end
    end
    for _, dir in ipairs(dirs) do
        local path = dir .. '/' .. file
        local there = dir ~= '' and io.open(path, 'rb')
        if there then
            there:close()
            return ffi.load(path)
        end
    end
    if windows or macos then
        error('azul: ' .. file .. ' was not found. Put it next to azul.lua, or name its folder in AZ_LIB_DIR.', 0)
    end
    return ffi.load('azul')
end
"#;

/// `libraryPath()` of the class in `Azul.php`, which has `libraryName()` already.
pub fn php_library_path(b: &mut CodeBuilder) {
    emit(b, &PHP.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '\'', ", ")));
}

const PHP: &str = r#"/**
 * The library file: in the folder that AZ_LIB_DIR names, next to this file, or
 * in the folders of the system. The current folder is not looked into: a file
 * that lies there by chance would run with the rights of the person. (Windows
 * and macOS would look there for a name without a folder.)
 *
 * @return string
 */
public static function libraryPath(): string
{
    $file = self::libraryName();
    $dirs = [(string) \getenv('AZ_LIB_DIR'), __DIR__];
    if (\PHP_OS_FAMILY === 'Darwin') {
        $dirs = \array_merge($dirs, \explode(':', (string) \getenv('DYLD_LIBRARY_PATH')), [{MACOS}]);
    } elseif (\PHP_OS_FAMILY === 'Windows') {
        $path = \explode(';', (string) \getenv('PATH'));
        $dirs = \array_merge($dirs, \preg_grep('~^(?:[A-Za-z]:[/\\\\]|\\\\\\\\)~', $path));
    }
    foreach ($dirs as $dir) {
        if ($dir !== '' && \is_file($dir . '/' . $file)) {
            return $dir . '/' . $file;
        }
    }
    if (\PHP_OS_FAMILY === 'Darwin' || \PHP_OS_FAMILY === 'Windows') {
        throw new \RuntimeException($file . ' was not found. Put it next to Azul.php, or name its folder in AZ_LIB_DIR.');
    }
    return $file;
}
"#;

/// `_azul_lib_candidates` of `azul.rb`: what `ffi_lib` is given.
pub fn ruby_candidates(b: &mut CodeBuilder) {
    emit(b, &RUBY.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '\'', ", ")));
}

const RUBY: &str = r#"# The files that are tried, in this order: in the folder that AZ_LIB_DIR names, next to this
# azul.rb (in the gem too), in the folders of the system. The current folder is not one of
# them: a file that lies there by chance would run with the rights of the person. Windows and
# macOS would look there for a name without a folder, so only the other systems get one.
_azul_lib_candidates = lambda do
  windows = FFI::Platform.windows?
  macos = FFI::Platform.mac?
  file = windows ? 'azul.dll' : macos ? 'libazul.dylib' : 'libazul.so'
  dirs = [ENV['AZ_LIB_DIR'].to_s, __dir__]
  dirs += ENV['DYLD_LIBRARY_PATH'].to_s.split(':') + [{MACOS}] if macos
  dirs += ENV['PATH'].to_s.split(';').grep(%r{\A(?:[A-Za-z]:[/\\]|\\\\)}) if windows
  found = dirs.reject(&:empty?).map { |dir| File.expand_path(file, dir) }.select { |path| File.file?(path) }
  if windows || macos
    raise LoadError, "azul: #{file} was not found. Put it next to azul.rb, or name its folder in AZ_LIB_DIR." if found.empty?
  else
    found << file
  end
  found
end.call
"#;

/// `azul-lib` of `azul.rkt`.
pub fn racket_library(b: &mut CodeBuilder) {
    emit(b, &RACKET.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', " ")));
}

const RACKET: &str = r#";; The library is taken from the folder that AZ_LIB_DIR names, from the one of
;; this azul.rkt, or from those of the system. The current folder is not looked
;; into: a file that lies there by chance would run with the rights of the
;; person. `ffi-lib` tries a name without a folder there, on every system, so it
;; gets whole paths, and the loader of the system is asked directly.
(require (only-in '#%foreign [ffi-lib system-ffi-lib]))
(define azul-lib
  (let* ([system (system-type)]
         [file (case system
                 [(macosx) "libazul.dylib"]
                 [(windows) "azul.dll"]
                 [else "libazul.so"])]
         [named (or (getenv "AZ_LIB_DIR") "")]
         [here (variable-reference->module-source (#%variable-reference))]
         [base (and (path? here) (let-values ([(base name dir?) (split-path here)]) base))]
         [listed (lambda (name) (path-list-string->path-list (or (getenv name) "") '()))]
         [dirs (append
                (if (string=? named "") '() (list (string->path named)))
                (if (path? base) (list base) '())
                (case system
                  [(macosx) (append (listed "DYLD_LIBRARY_PATH") (map string->path '({MACOS})))]
                  [(windows) (filter absolute-path? (listed "PATH"))]
                  [else '()]))])
    (or (for/or ([dir (in-list dirs)])
          (let ([path (path->complete-path (build-path dir file))])
            (and (file-exists? path) (ffi-lib path))))
        (if (memq system '(macosx windows))
            (error 'azul "~a was not found. Put it next to azul.rkt, or name its folder in AZ_LIB_DIR." file)
            (system-ffi-lib file)))))
"#;

/// `azulLibrary()` of `azul.nim`, which the `dynlib` pragmas of its functions call.
pub fn nim_library(b: &mut CodeBuilder) {
    emit(b, &NIM.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const NIM: &str = r#"from std/os import absolutePath, fileExists, getAppDir, getEnv, isAbsolute, `/`
from std/strutils import split

# The library is taken from the folder that AZ_LIB_DIR names, from the one of
# the program, or from those of the system. The current folder is not looked
# into: a file that lies there by chance would run with the rights of the
# person. Windows and macOS would look there for a name without a folder, so
# only the other systems get one.
proc azulLibrary*(): string =
  const file =
    when defined(windows): "azul.dll"
    elif defined(macosx): "libazul.dylib"
    else: "libazul.so"
  var dirs = @[getEnv("AZ_LIB_DIR"), getAppDir()]
  when defined(macosx):
    dirs.add getEnv("DYLD_LIBRARY_PATH").split(':')
    dirs.add [{MACOS}]
  elif defined(windows):
    for dir in getEnv("PATH").split(';'):
      if dir.isAbsolute: dirs.add dir
  for dir in dirs:
    if dir.len > 0 and fileExists(dir / file):
      return absolutePath(dir / file)
  when defined(macosx) or defined(windows):
    quit("azul: " & file & " was not found. Put it next to the program, or name its folder in AZ_LIB_DIR.")
  else:
    return file
"#;

/// The lines of `azul.lisp` that find and load the library.
pub fn lisp_load(b: &mut CodeBuilder) {
    emit(b, &LISP.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', " ")));
}

const LISP: &str = r#";; The library is taken from the folder that AZ_LIB_DIR names, from the one of
;; this azul.lisp, or from those of the system. The current folder is not looked
;; into: a file that lies there by chance would run with the rights of the
;; person. Windows and macOS would look there for a name without a folder (CFFI
;; does it itself on macOS), so only the other systems get one.
(defun %azul-library (sources)
  (let* ((windows (uiop:os-windows-p))
         (macos (uiop:os-macosx-p))
         (file (cond (windows "azul.dll") (macos "libazul.dylib") (t "libazul.so")))
         (listed (lambda (name separator)
                   (uiop:split-string (or (uiop:getenv name) "") :separator separator)))
         (dirs (append (list (or (uiop:getenv "AZ_LIB_DIR") ""))
                       (mapcar #'uiop:pathname-directory-pathname (remove nil sources))
                       (cond (macos (append (funcall listed "DYLD_LIBRARY_PATH" ":") (list {MACOS})))
                             (windows (remove-if-not #'uiop:absolute-pathname-p (funcall listed "PATH" ";")))))))
    (or (loop for dir in (remove "" dirs :test #'equal)
              for path = (uiop:file-exists-p
                          (uiop:merge-pathnames* file (uiop:ensure-directory-pathname dir)))
              when path return (truename path))
        (if (or windows macos)
            (error "azul: ~a was not found. Put it next to azul.lisp, or name its folder in AZ_LIB_DIR." file)
            file))))
;; A compiled file lies in a cache; the first path is the one of its source.
(load-foreign-library
 (%azul-library (list #.(or *compile-file-truename* *load-truename*) *load-truename*)))
"#;

/// The members of the class `AzulLibrary` in `AzulLibrary.java`, whose `PATH` JNA is given.
pub fn java_library(b: &mut CodeBuilder) {
    emit(b, &JAVA.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const JAVA: &str = r#"/**
 * The libazul that JNA loads: from a folder of -Djna.library.path, from the one
 * that AZ_LIB_DIR names, from the one of this jar, out of the jar itself, or from
 * those of the system. The current folder is not looked into: a file that lies
 * there by chance would run with the rights of the person. (Windows and macOS
 * would look there for a name without a folder.)
 */
final class AzulLibrary {
    static final String PATH = find();

    private AzulLibrary() {}

    private static String find() {
        boolean windows = com.sun.jna.Platform.isWindows();
        boolean macos = com.sun.jna.Platform.isMac();
        String file = windows ? "azul.dll" : macos ? "libazul.dylib" : "libazul.so";
        List<String> dirs = split(System.getProperty("jna.library.path"));
        dirs.add(System.getenv("AZ_LIB_DIR"));
        dirs.add(ownFolder());
        String found = firstWith(file, dirs);
        if (found != null) return found;
        try {
            return Native.extractFromResourcePath("azul", AzulLibrary.class.getClassLoader()).getAbsolutePath();
        } catch (java.io.IOException notInTheJar) {
            // the folders of the system are next
        }
        if (!windows && !macos) return "azul";
        if (macos) {
            dirs = split(System.getenv("DYLD_LIBRARY_PATH"));
            dirs.addAll(Arrays.asList({MACOS}));
        } else {
            dirs = split(System.getenv("PATH"));
            dirs.removeIf(dir -> !new java.io.File(dir).isAbsolute());
        }
        found = firstWith(file, dirs);
        if (found != null) return found;
        throw new UnsatisfiedLinkError(file + " was not found. Put it next to the jar, or name its folder in AZ_LIB_DIR.");
    }

    private static List<String> split(String dirs) {
        return new java.util.ArrayList<>(Arrays.asList((dirs == null ? "" : dirs).split(java.io.File.pathSeparator)));
    }

    private static String firstWith(String file, List<String> dirs) {
        for (String dir : dirs) {
            java.io.File path = new java.io.File(dir, file);
            if (dir != null && !dir.isEmpty() && path.isFile()) return path.getAbsolutePath();
        }
        return null;
    }

    private static String ownFolder() {
        try {
            java.io.File own = new java.io.File(AzulLibrary.class.getProtectionDomain().getCodeSource().getLocation().toURI());
            return own.isDirectory() ? own.getPath() : own.getParent();
        } catch (java.net.URISyntaxException | RuntimeException elsewhere) {
            return null; // the class does not come from a file
        }
    }
}
"#;

/// The object `AzulLibrary` in `Azul.kt`, whose `path` JNA is given.
pub fn kotlin_library(b: &mut CodeBuilder) {
    emit(b, &KOTLIN.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const KOTLIN: &str = r#"/**
 * The libazul that JNA loads: from a folder of -Djna.library.path, from the one
 * that AZ_LIB_DIR names, from the one of this jar, out of the jar itself, or from
 * those of the system. The current folder is not looked into: a file that lies
 * there by chance would run with the rights of the person. (Windows and macOS
 * would look there for a name without a folder.)
 */
internal object AzulLibrary {
    val path: String = find()

    private fun find(): String {
        val windows = com.sun.jna.Platform.isWindows()
        val macos = com.sun.jna.Platform.isMac()
        val file = if (windows) "azul.dll" else if (macos) "libazul.dylib" else "libazul.so"
        val named = split(System.getProperty("jna.library.path")) + listOf(System.getenv("AZ_LIB_DIR"), ownFolder())
        firstWith(file, named)?.let { return it }
        try {
            return Native.extractFromResourcePath("azul", AzulLibrary::class.java.classLoader).absolutePath
        } catch (notInTheJar: java.io.IOException) {
            // the folders of the system are next
        }
        val system = when {
            macos -> split(System.getenv("DYLD_LIBRARY_PATH")) + listOf({MACOS})
            windows -> split(System.getenv("PATH")).filter { java.io.File(it).isAbsolute }
            else -> return "azul"
        }
        return firstWith(file, system)
            ?: throw UnsatisfiedLinkError("$file was not found. Put it next to the jar, or name its folder in AZ_LIB_DIR.")
    }

    private fun split(dirs: String?): List<String> = (dirs ?: "").split(java.io.File.pathSeparator)

    private fun firstWith(file: String, dirs: List<String?>): String? =
        dirs.filter { !it.isNullOrEmpty() }.map { java.io.File(it, file) }.firstOrNull { it.isFile }?.absolutePath

    private fun ownFolder(): String? = try {
        val own = java.io.File(AzulLibrary::class.java.protectionDomain.codeSource.location.toURI())
        if (own.isDirectory) own.path else own.parent
    } catch (elsewhere: Exception) {
        null // the class does not come from a file
    }
}
"#;

/// The constant `LIBAZUL` of `azul.jl`, which every `ccall` names.
pub fn julia_library(b: &mut CodeBuilder) {
    emit(b, &JULIA.replace("{MACOS}", &quoted(&MACOS_LIB_DIRS, '"', ", ")));
}

const JULIA: &str = r#"# The libazul that `ccall` opens at the first call: the file that AZUL_LIB names,
# the one in the folder that AZ_LIB_DIR names, the one next to this file, or the
# one of the system. The current folder is not looked into: a file that lies there
# by chance would run with the rights of the person. (Windows and macOS would look
# there for a name without a folder.)
function _az_library()
    named = get(ENV, "AZUL_LIB", "")
    isempty(named) || return named
    file = Sys.iswindows() ? "azul.dll" : Sys.isapple() ? "libazul.dylib" : "libazul.so"
    dirs = String[@__DIR__]
    dir = get(ENV, "AZ_LIB_DIR", "")
    isempty(dir) || pushfirst!(dirs, abspath(dir))
    if Sys.isapple()
        append!(dirs, split(get(ENV, "DYLD_LIBRARY_PATH", ""), ':'; keepempty = false))
        append!(dirs, [{MACOS}])
    elseif Sys.iswindows()
        append!(dirs, filter(isabspath, split(get(ENV, "PATH", ""), ';'; keepempty = false)))
    end
    for dir in dirs
        path = joinpath(dir, file)
        isfile(path) && return path
    end
    # Not there: the error of the first call then names the place next to this file.
    (Sys.iswindows() || Sys.isapple()) && return joinpath(@__DIR__, file)
    return file
end
const LIBAZUL = _az_library()
"#;

#[cfg(test)]
#[path = "library_search_test.rs"]
mod library_search_test;
