// check.mjs: the page script of https://tools.azlin.io/check. Paste a GitHub Actions workflow file and see which jobs the WASM lane
// of azci can run, and why not for the others.
//
// The script runs in the browser and nowhere else. It reads the file in the page and sends it nowhere; the one request it makes
// is GET /v1/index.json, to know which tools the store has and their versions. It has no dependencies. It is one file, served
// as it is by the Worker (worker.mjs, GET /check.js), and the tests import it (check-test.mjs).
//
// It is a short reader on purpose: it reads the file alone, not the scripts and actions of a checkout, and it does not run the
// expressions of the file. `azci check` gives the exact answer.
//
// The table below is made from the Rust side of `azci check` (libs/azci/src) by make-check-script.mjs: the actions it handles, the
// programs that stand for a tool, the programs that need a native node, the words of the shell, and the names that only GitHub
// has. Do not edit it by hand; check-test.mjs fails when it differs from the Rust side.

// BEGIN GENERATED TABLE
export const TABLE = {
  actions: [
    {"name":"actions/checkout","rule":"builtin","note":"the checkout is copied into the job"},
    {"name":"actions/cache","rule":"builtin","note":"a directory cache"},
    {"name":"Swatinem/rust-cache","rule":"builtin","note":"a directory cache"},
    {"name":"actions/upload-artifact/merge","rule":"missing","note":"azci does not put artifacts together"},
    {"name":"actions/upload-artifact","rule":"builtin","note":"artifacts go back to the submitter"},
    {"name":"actions/download-artifact","rule":"builtin","note":"artifacts come from earlier jobs"},
    {"name":"actions/upload-pages-artifact","rule":"builtin","note":"the pages are an artifact of the run"},
    {"name":"actions/configure-pages","rule":"builtin","note":"the address of the pages is the one that azproxy serves"},
    {"name":"dtolnay/rust-toolchain","rule":"tools","tools":["rustc","cargo"]},
    {"name":"actions-rs/toolchain","rule":"tools","tools":["rustc","cargo"]},
    {"name":"actions-rust-lang/setup-rust-toolchain","rule":"tools","tools":["rustc","cargo"]},
    {"name":"actions/setup-python","rule":"tools","tools":["python"]},
    {"name":"actions/setup-node","rule":"tools","tools":["node"]},
    {"name":"actions/setup-java","rule":"missing","note":"no Java for WASM"},
    {"name":"actions/setup-dotnet","rule":"missing","note":"no .NET for WASM"},
    {"name":"actions/setup-go","rule":"tools","tools":["go"]},
    {"name":"ruby/setup-ruby","rule":"tools","tools":["ruby"]},
    {"name":"fwilhe2/setup-kotlin","rule":"missing","note":"no Kotlin for WASM"},
    {"name":"haskell-actions/setup","rule":"missing","note":"no Haskell for WASM"},
    {"name":"ocaml/setup-ocaml","rule":"missing","note":"no OCaml for WASM"},
    {"name":"mlugg/setup-zig","rule":"missing","note":"no Zig for WASM"},
    {"name":"crystal-lang/install-crystal","rule":"missing","note":"no Crystal for WASM"},
    {"name":"dlang-community/setup-dlang","rule":"missing","note":"no D for WASM"},
    {"name":"msys2/setup-msys2","rule":"missing","note":"a Windows toolchain"},
    {"name":"docker/setup-buildx-action","rule":"missing","note":"unsupported: docker"},
    {"name":"docker/build-push-action","rule":"missing","note":"unsupported: docker"},
    {"name":"docker/login-action","rule":"missing","note":"unsupported: docker"},
    {"name":"browser-actions/setup-chrome","rule":"native","note":"a browser cannot run in WASM; run these on a node with Chrome (@native)"},
    {"name":"actions/setup-ruby","rule":"tools","tools":["ruby"]},
  ],
  native: [
    ["brew","Homebrew: a Mac node"],
    ["codesign","signing: a Mac node"],
    ["xcrun","Xcode tools: a Mac node"],
    ["xcodebuild","Xcode: a Mac node"],
    ["xcode-select","Xcode: a Mac node"],
    ["hdiutil","disk images: a Mac node"],
    ["security","the keychain: a Mac node"],
    ["lipo","Apple linker tools: a Mac node"],
    ["install_name_tool","Apple linker tools: a Mac node"],
    ["otool","Apple linker tools: a Mac node"],
    ["dsymutil","Apple linker tools: a Mac node"],
    ["plutil","property lists: a Mac node"],
    ["spctl","Gatekeeper: a Mac node"],
    ["pkgbuild","installer packages: a Mac node"],
    ["productbuild","installer packages: a Mac node"],
    ["pkgutil","installer packages: a Mac node"],
    ["notarytool","notarising: a Mac node"],
    ["stapler","notarising: a Mac node"],
    ["sw_vers","the system version: a Mac node"],
    ["osascript","scripting: a Mac node"],
    ["iconutil","icons: a Mac node"],
    ["sips","images: a Mac node"],
    ["ditto","copying: a Mac node"],
    ["launchctl","services: a Mac node"],
    ["defaults","preferences: a Mac node"],
  ],
  unavailable: [
    ["apt-get","no apt in WASM; add the library as a tool, e.g. libssl"],
    ["apt","no apt in WASM; add the library as a tool, e.g. libssl"],
    ["apt-cache","no apt in WASM; add the library as a tool, e.g. libssl"],
    ["dpkg","no apt in WASM; add the library as a tool, e.g. libssl"],
    ["dnf","no package manager in WASM; add the library as a tool"],
    ["yum","no package manager in WASM; add the library as a tool"],
    ["apk","no package manager in WASM; add the library as a tool"],
    ["pacman","no package manager in WASM; add the library as a tool"],
    ["snap","no package manager in WASM; add the library as a tool"],
    ["systemctl","a system service needs a real host"],
    ["service","a system service needs a real host"],
    ["choco","Windows only"],
    ["msbuild","Windows only"],
    ["nuget","Windows only"],
    ["signtool","Windows only"],
    ["vswhere","Windows only"],
    ["reg","Windows only"],
  ],
  cargoOwn: [
    "build",
    "b",
    "check",
    "c",
    "clean",
    "doc",
    "d",
    "new",
    "init",
    "add",
    "remove",
    "run",
    "r",
    "test",
    "t",
    "bench",
    "update",
    "search",
    "publish",
    "install",
    "uninstall",
    "fetch",
    "fix",
    "metadata",
    "tree",
    "vendor",
    "package",
    "login",
    "logout",
    "owner",
    "yank",
    "locate-project",
    "pkgid",
    "rustc",
    "rustdoc",
    "config",
    "version",
    "help",
    "generate-lockfile",
    "report",
  ],
  cargoNeeds: [
    ["fmt","rustfmt"],
    ["clippy","clippy-driver"],
  ],
  cargoTakesValue: [
    "-Z",
    "-C",
    "--config",
    "--color",
    "--manifest-path",
  ],
  provides: [
    ["azci-bash",["bash","sh"]],
    ["coreutils",["arch","b2sum","base32","base64","basename","basenc","cat","cksum","comm","cp","csplit","cut","date","dd","dir","dircolors","dirname","echo","env","expand","expr","factor","false","fmt","fold","head","hostid","join","link","ln","ls","md5sum","mkdir","mktemp","mv","nice","nl","nohup","nproc","numfmt","od","paste","pathchk","pr","printenv","printf","ptx","pwd","readlink","realpath","rm","rmdir","seq","sha1sum","sha224sum","sha256sum","sha384sum","sha512sum","shred","shuf","sleep","sort","split","sum","tac","tail","tee","test","touch","tr","true","truncate","tsort","tty","uname","unexpand","uniq","unlink","vdir","wc","yes"]],
    ["wasix-coreutils",["chgrp","chmod","chown","df","du","groups","hostname","id","install","kill","logname","mkfifo","mknod","pinky","stat","stty","sync","uptime","users","who","whoami"]],
    ["timeout",["timeout"]],
    ["jaq",["jaq"]],
    ["gettext",["envsubst","gettext","ngettext"]],
    ["node-tools",["npm","npx","corepack","yarn","yarnpkg"]],
    ["grep",["grep","egrep","fgrep"]],
    ["sed",["sed"]],
    ["tar",["tar"]],
    ["find",["find","xargs"]],
    ["gawk",["gawk","awk"]],
    ["jq",["jq"]],
    ["diffutils",["diff","cmp","diff3","sdiff"]],
    ["gzip",["gzip","gunzip","zcat"]],
    ["python",["python","python3","python3.13","pip"]],
    ["perl",["perl","cpanm","shasum","prove","json_pp"]],
    ["node",["node","pnpm","edge","edgejs","edge-npm-internal"]],
    ["php",["php","composer"]],
    ["git",["git","git-remote-http","git-remote-https"]],
    ["curl",["curl"]],
    ["wget",["wget"]],
    ["clang",["clang","lld","wasm-ld","llvm-ar","llvm-nm"]],
    ["wild",["ld","ld.lld","ld.wild","wild"]],
    ["binutils",["strings","objdump","readelf","nm","size","strip","objcopy","ar","ranlib","addr2line","c++filt","elfedit"]],
    ["cargo",["cargo"]],
    ["rustc",["rustc","clippy-driver","rustfmt","cargo-clippy","cargo-fmt"]],
    ["sqlite3",["sqlite3"]],
    ["lua",["lua","lua5.1"]],
    ["luau",["luau"]],
    ["luajit-syntax",["luajit"]],
    ["gpg-sign",["gpg","gpg2"]],
    ["createrepo-c",["createrepo_c","createrepo"]],
    ["make",["make","gmake"]],
    ["m4",["m4"]],
    ["wasix-bison",["bison"]],
    ["wasix-flex",["flex"]],
    ["wasix-gperf",["gperf"]],
    ["wasix-nasm",["nasm","ndisasm"]],
    ["wasix-re2c",["re2c"]],
    ["pkgconf",["pkgconf","pkg-config"]],
    ["patch",["patch"]],
    ["bzip2",["bzip2","bunzip2","bzcat","bzip2recover"]],
    ["xz",["xz","unxz","xzcat","lzma","unlzma","lzcat","xzdec","lzmainfo"]],
    ["zip",["zip","zipnote","zipsplit"]],
    ["unzip",["unzip","funzip","zipinfo"]],
    ["zstd",["zstd","unzstd","zstdcat"]],
    ["wasix-cpio",["cpio"]],
    ["openssl",["openssl"]],
    ["wasix-libxml2",["xmllint","xmlcatalog"]],
    ["wasix-bc",["bc","dc"]],
    ["wasix-dash",["dash"]],
    ["wasix-ruff",["ruff"]],
    ["wasix-hyperfine",["hyperfine"]],
    ["wasix-tokei",["tokei"]],
    ["wasix-typos",["typos"]],
    ["wasix-stylua",["stylua"]],
    ["wasix-valkey",["valkey-server"]],
    ["rg",["rg"]],
    ["fd",["fd"]],
    ["wabt",["wat2wasm","wast2json","wasm2wat","wasm-interp","wasm-validate","wasm-strip"]],
    ["cmake",["cmake","ctest","cpack"]],
    ["autotools",["autoconf","autoheader","autom4te","autoreconf","autoscan","autoupdate","ifnames","aclocal","automake","libtoolize"]],
    ["postgresql",["psql","pg_dump","pg_dumpall","pg_restore","pg_isready","createdb","dropdb","createuser","dropuser","vacuumdb","reindexdb","clusterdb","pgbench","initdb","postgres","pg_ctl","pg_controldata","pg_resetwal","pg_checksums","pg_basebackup","pg_waldump"]],
    ["ruby",["ruby","gem","bundle","rake","irb","erb"]],
    ["go",["go","gofmt"]],
  ],
  builtins: [
    "cd",
    "echo",
    "export",
    "set",
    "unset",
    "test",
    "[",
    "[[",
    "true",
    "false",
    "exit",
    "return",
    "read",
    "printf",
    "pwd",
    "shift",
    "trap",
    "wait",
    "ulimit",
    "umask",
    "alias",
    ":",
    "let",
    "local",
    "declare",
    "typeset",
    "type",
    "hash",
    "break",
    "continue",
    "readonly",
    "getopts",
    "pushd",
    "popd",
    "dirs",
    "enable",
    "builtin",
    "command",
    "source",
    ".",
    "bind",
    "mapfile",
    "readarray",
    "times",
    "jobs",
    "compgen",
    "shopt",
    "complete",
    "kill",
    "bg",
    "fg",
    "disown",
    "caller",
    "help",
    "suspend",
    "logout",
  ],
  keywords: [
    "if",
    "then",
    "elif",
    "else",
    "do",
    "while",
    "until",
    "time",
    "!",
    "{",
    "}",
    "coproc",
  ],
  closers: [
    "fi",
    "done",
    "esac",
    "}",
    "in",
  ],
  wrappers: [
    {"name":"env","withValue":["-u","-C","-S"]},
    {"name":"sudo","withValue":["-u","-g","-h","-p","-C","-D","-R","-T","-U"]},
    {"name":"doas","withValue":["-u","-C"]},
    {"name":"time","withValue":["-f","-o"]},
    {"name":"nohup","withValue":[]},
    {"name":"exec","withValue":["-a"]},
    {"name":"nice","withValue":["-n"]},
    {"name":"ionice","withValue":["-c","-n","-p"]},
    {"name":"stdbuf","withValue":["-i","-o","-e"]},
    {"name":"setsid","withValue":[]},
    {"name":"timeout","withValue":["-s","-k"]},
    {"name":"gtimeout","withValue":["-s","-k"]},
    {"name":"xargs","withValue":["-I","-n","-P","-d","-L","-s","-E","-a","-J"]},
  ],
  network: {
    always: [
      "curl",
      "wget",
      "ssh",
      "scp",
      "sftp",
      "rsync",
      "ftp",
      "nc",
      "ncat",
      "telnet",
      "ping",
      "dig",
      "nslookup",
      "gh",
      "aws",
      "gcloud",
      "az",
      "skopeo",
      "crane",
      "aria2c",
      "npx",
      "bunx",
      "pnpx",
    ],
    words: [
      [["pip","pip3","pipx","uv","poetry","conda","mamba"],["install","download","add","sync","update","upgrade","lock","wheel"]],
      [["npm","yarn","pnpm","bun"],["install","i","ci","add","publish","update","up","upgrade","view","info","audit","login","whoami","dlx","exec","create"]],
      [["git"],["clone","fetch","pull","push","ls-remote"]],
      [["cargo"],["fetch","install","publish","search","login","logout","owner","yank","update","add","vendor","generate-lockfile"]],
      [["apt-get","apt"],["update","install","upgrade","dist-upgrade","download","source"]],
      [["go"],["get","install","mod","work"]],
      [["docker","podman"],["pull","push","login"]],
    ],
    optionsWithValue: [
      "-C",
      "-c",
      "--git-dir",
      "--work-tree",
      "--prefix",
    ],
  },
  github: {
    providedVariables: [
      "GITHUB_REPOSITORY",
      "GITHUB_REPOSITORY_OWNER",
      "GITHUB_SHA",
      "GITHUB_REF",
      "GITHUB_REF_NAME",
      "GITHUB_REF_TYPE",
      "GITHUB_EVENT_NAME",
      "GITHUB_HEAD_REF",
      "GITHUB_BASE_REF",
      "GITHUB_SERVER_URL",
      "GITHUB_API_URL",
      "GITHUB_GRAPHQL_URL",
      "GITHUB_WORKSPACE",
      "GITHUB_WORKFLOW",
      "GITHUB_JOB",
      "GITHUB_RUN_ID",
      "GITHUB_RUN_ATTEMPT",
      "GITHUB_ACTION",
      "GITHUB_ACTION_PATH",
      "GITHUB_ACTION_REF",
      "GITHUB_ACTION_REPOSITORY",
      "GITHUB_ACTIONS",
      "GITHUB_ENV",
      "GITHUB_OUTPUT",
      "GITHUB_PATH",
      "GITHUB_STATE",
      "GITHUB_STEP_SUMMARY",
      "GITHUB_EVENT_PATH",
      "RUNNER_OS",
      "RUNNER_ARCH",
      "RUNNER_NAME",
      "RUNNER_TEMP",
      "RUNNER_TOOL_CACHE",
      "RUNNER_ENVIRONMENT",
      "RUNNER_WORKSPACE",
    ],
    variablePrefixes: [
      "GITHUB_",
      "RUNNER_",
    ],
    providedContext: [
      "repository",
      "repository_owner",
      "sha",
      "ref",
      "ref_name",
      "ref_type",
      "event_name",
      "head_ref",
      "base_ref",
      "server_url",
      "api_url",
      "graphql_url",
      "workspace",
      "workflow",
      "job",
      "run_id",
      "run_attempt",
      "action",
      "action_path",
      "action_ref",
      "action_repository",
    ],
    references: [
      ["secrets","secret"],
      ["inputs","context"],
      ["vars","context"],
      ["github","context"],
    ],
  },
  needsNativeNode: {
    osSdkNotes: [
      "windows only",
      "a windows toolchain",
      "no windows node",
    ],
    kernelNotes: [
      "real host",
      "unsupported: docker",
      "asks for the kernel of the machine",
    ],
    graphicsWords: [
      "browser",
      "chrome",
      "chromium",
      "firefox",
      "xvfb",
      "webdriver",
    ],
    browsers: [
      "google-chrome",
      "chromium",
      "chrome",
      "chromedriver",
      "firefox",
      "geckodriver",
      "xvfb-run",
    ],
  },
};
// END GENERATED TABLE

// What the script reads at most. A file or a part of it over a limit is said so and is not read: the script never stops with an error.
export const LIMITS = {
  bytes: 2 * 1024 * 1024,
  lines: 100_000,
  depth: 32,
  items: 10_000,
  jobs: 1_000,
  steps: 2_000,
  cells: 256,
  work: 100_000,
  commands: 20_000,
  script: 1 << 20,
  tools: 10_000,
};

// What a job is, from the worst of what its steps need.
export const STATES = {
  ready: "ready for the WASM lane",
  tool: "needs a tool the store does not have",
  native: "needs a native node",
  github: "GitHub-only",
  unsure: "cannot be told from the file alone",
  skipped: "left out by an `if:` of the run",
};
// The worst of what a job needs decides, as in `azci check`: GitHub-only is worse than a native node, which is worse than a tool.
// What only the checkout can tell comes after them.
const ORDER = ["github", "native", "tool", "unsure"];

// ---------------------------------------------------------------------------------------------------------------------------
// YAML: the part that workflow files use. Block and flow collections, plain and quoted text, `|` and `>` text. Every scalar is a
// string; an empty value is null. Anchors, aliases and tags are not read, and a file that has one is said so with its line.

export class YamlError extends Error {
  constructor(line, why) {
    super(`line ${line}: ${why}`);
    this.line = line;
  }
}

const isSequenceLine = (content) => /^-(\s|$)/.test(content);
const cutComment = (text) => text.replace(/(^|\s)#.*$/, "");

// The text of a quoted scalar that starts at text[from], and the index after its closing quote; null when it does not end here.
function scanQuoted(text, from) {
  const quote = text[from];
  let out = "";
  for (let at = from + 1; at < text.length; at += 1) {
    const char = text[at];
    if (quote === "'" && char === "'") {
      if (text[at + 1] !== "'") return { text: out, end: at + 1 };
      out += "'";
      at += 1;
    } else if (quote === '"' && char === '"') {
      return { text: out, end: at + 1 };
    } else if (quote === '"' && char === "\\") {
      const next = text[at + 1];
      at += 1;
      const escapes = { n: "\n", t: "\t", r: "\r", '"': '"', "\\": "\\", "/": "/", 0: "\0", " ": " " };
      if (next === "u" || next === "x") {
        const width = next === "u" ? 4 : 2;
        const code = Number.parseInt(text.slice(at + 1, at + 1 + width), 16);
        out += Number.isNaN(code) ? next : String.fromCodePoint(code);
        at += width;
      } else {
        out += escapes[next] ?? next ?? "";
      }
    } else {
      out += char;
    }
  }
  return null;
}

// The end of the flow collection that starts at text[0], or -1 when it is not closed in this text.
function flowEnd(text) {
  let depth = 0;
  for (let at = 0; at < text.length; at += 1) {
    const char = text[at];
    if (char === '"' || char === "'") {
      const quoted = scanQuoted(text, at);
      if (!quoted) return -1;
      at = quoted.end - 1;
    } else if (char === "[" || char === "{") {
      depth += 1;
    } else if (char === "]" || char === "}") {
      depth -= 1;
      if (depth === 0) return at + 1;
    }
  }
  return -1;
}

export function readYaml(source) {
  const lines = source.replace(/^\uFEFF/, "").split(/\r\n|\r|\n/);
  if (lines.length > LIMITS.lines) throw new YamlError(LIMITS.lines, `the file has more than ${LIMITS.lines} lines`);
  let at = 0;
  const fail = (why, line = at) => {
    throw new YamlError(line + 1, why);
  };
  const blank = (line) => /^\s*(#.*)?$/.test(line);
  const next = () => {
    while (at < lines.length && blank(lines[at])) at += 1;
    return at < lines.length;
  };
  const indent = (index) => {
    const lead = /^[ \t]*/.exec(lines[index])[0];
    if (lead.includes("\t")) fail("a tab indents this line; YAML wants spaces", index);
    return lead.length;
  };

  // The key at the start of a line, from the text after the indent: its name and the index after its colon. Null: not a key.
  const keyOf = (content) => {
    if (/^[[{|>&*!%@`]/.test(content) || content.startsWith("#") || isSequenceLine(content)) return null;
    if (content[0] === '"' || content[0] === "'") {
      const quoted = scanQuoted(content, 0);
      const colon = quoted && /^\s*:(?=\s|$)/.exec(content.slice(quoted.end));
      return colon ? { name: quoted.text, end: quoted.end + colon[0].length } : null;
    }
    for (let colon = content.indexOf(":"); colon >= 0; colon = content.indexOf(":", colon + 1)) {
      if (colon + 1 === content.length || /\s/.test(content[colon + 1])) {
        const name = content.slice(0, colon).trimEnd();
        return /(^|\s)#/.test(name) ? null : { name, end: colon + 1 };
      }
    }
    return null;
  };

  const block = (min, depth) => {
    if (depth > LIMITS.depth) fail(`nested deeper than ${LIMITS.depth} levels`);
    if (!next()) return null;
    const lead = indent(at);
    if (lead < min) return null;
    const content = lines[at].slice(lead);
    if (isSequenceLine(content)) return sequence(lead, depth);
    if (keyOf(content)) return mapping(lead, depth);
    return value(content, lead - 1, depth, false);
  };

  const sequence = (lead, depth) => {
    const items = [];
    while (next() && indent(at) === lead && isSequenceLine(lines[at].slice(lead))) {
      if (items.length >= LIMITS.items) fail(`more than ${LIMITS.items} items in one list`);
      const rest = lines[at].slice(lead + 1);
      const body = rest.trimStart();
      if (body === "" || body.startsWith("#")) {
        items.push(value("", lead, depth + 1, false));
      } else if (keyOf(body) || isSequenceLine(body)) {
        // the dash and its spaces become spaces: the item is then read at its own indent
        const own = lead + 1 + (rest.length - body.length);
        lines[at] = " ".repeat(own) + body;
        items.push(block(own, depth + 1));
      } else {
        items.push(value(body, lead, depth + 1, false));
      }
    }
    if (next() && indent(at) > lead) fail("this line is indented more than the list it follows");
    return items;
  };

  const mapping = (lead, depth) => {
    const map = Object.create(null);
    let count = 0;
    while (next() && indent(at) === lead) {
      const content = lines[at].slice(lead);
      const key = keyOf(content);
      if (!key) fail("expected a key: value here");
      if (key.name in map) fail(`the key ${key.name} is there twice`);
      count += 1;
      if (count > LIMITS.items) fail(`more than ${LIMITS.items} keys in one mapping`);
      map[key.name] = value(content.slice(key.end), lead, depth + 1, true);
    }
    if (next() && indent(at) > lead) fail("this line is indented more than the line above it");
    return map;
  };

  // The value after `key:` or `- ` on line `at`. When it is done `at` is the first line that is not part of it.
  const value = (text, parent, depth, mapValue) => {
    const rest = text.trimStart();
    if (rest === "" || rest.startsWith("#")) {
      at += 1;
      if (!next()) return null;
      const lead = indent(at);
      if (lead > parent) return block(parent + 1, depth + 1);
      if (mapValue && lead === parent && isSequenceLine(lines[at].slice(lead))) return sequence(lead, depth + 1);
      return null;
    }
    if (rest[0] === "|" || rest[0] === ">") return blockText(rest, parent);
    if (rest[0] === "[" || rest[0] === "{") return flow(rest, depth);
    if (rest[0] === '"' || rest[0] === "'") return quoted(rest);
    if ("&*!".includes(rest[0])) fail("anchors, aliases and tags are not read here");
    return plain(rest, parent);
  };

  const quoted = (rest) => {
    const first = at;
    let buffer = rest;
    for (;;) {
      const found = scanQuoted(buffer, 0);
      if (found) {
        const after = buffer.slice(found.end).trim();
        if (after !== "" && !after.startsWith("#")) fail("there is text after the closing quote");
        at += 1;
        return found.text;
      }
      at += 1;
      if (at >= lines.length) fail("a quoted text that does not end", first);
      buffer += ` ${lines[at].trim()}`;
    }
  };

  const plain = (rest, parent) => {
    let text = cutComment(rest).trimEnd();
    at += 1;
    while (at < lines.length && !blank(lines[at]) && indent(at) > parent) {
      text += ` ${cutComment(lines[at]).trim()}`;
      at += 1;
    }
    return text;
  };

  const blockText = (rest, parent) => {
    const head = /^([|>])([+-]?)([1-9]?)([+-]?)\s*(#.*)?$/.exec(rest);
    if (!head) fail("a | or > text with something after it that is not read");
    const keep = head[2] === "+" || head[4] === "+";
    const strip = head[2] === "-" || head[4] === "-";
    let width = head[3] ? Math.max(parent, 0) + Number(head[3]) : null;
    at += 1;
    const body = [];
    while (at < lines.length) {
      const line = lines[at];
      if (line.trim() === "") {
        body.push("");
      } else {
        const lead = /^ */.exec(line)[0].length;
        if (width === null) {
          if (lead <= parent) break;
          width = lead;
        }
        if (lead < width) break;
        body.push(line.slice(width));
      }
      at += 1;
    }
    while (!keep && body.length > 0 && body[body.length - 1] === "") body.pop();
    let text = body.join("\n");
    if (head[1] === ">") {
      text = "";
      for (const line of body) text += line === "" ? "\n" : text === "" || text.endsWith("\n") ? line : ` ${line}`;
    }
    return strip || text === "" ? text : `${text}\n`;
  };

  const flow = (rest, depth) => {
    const first = at;
    let text = rest;
    let end = flowEnd(text);
    while (end < 0) {
      at += 1;
      if (at >= lines.length) fail("a [ or { that is not closed", first);
      text += ` ${/["']/.test(lines[at]) ? lines[at].trim() : cutComment(lines[at]).trim()}`;
      end = flowEnd(text);
    }
    const after = text.slice(end).trim();
    if (after !== "" && !after.startsWith("#")) fail("there is text after the closing bracket");
    at += 1;
    const read = { text: text.slice(0, end), at: 0 };
    return flowValue(read, depth, first);
  };

  const flowValue = (read, depth, line) => {
    if (depth > LIMITS.depth) fail(`nested deeper than ${LIMITS.depth} levels`, line);
    const skip = () => {
      while (/\s/.test(read.text[read.at] ?? "x")) read.at += 1;
    };
    skip();
    const char = read.text[read.at];
    if (char === "[" || char === "{") {
      const close = char === "[" ? "]" : "}";
      const out = char === "[" ? [] : Object.create(null);
      read.at += 1;
      for (;;) {
        skip();
        if (read.text[read.at] === close) {
          read.at += 1;
          return out;
        }
        if (read.at >= read.text.length) fail("a [ or { that is not closed", line);
        if (out.length > LIMITS.items) fail(`more than ${LIMITS.items} items in one list`, line);
        if (char === "[") {
          out.push(flowValue(read, depth + 1, line));
        } else {
          const name = flowText(read, ":,}", line);
          skip();
          let item = null;
          if (read.text[read.at] === ":") {
            read.at += 1;
            item = flowValue(read, depth + 1, line);
          }
          out[name] = item;
        }
        skip();
        if (read.text[read.at] === ",") read.at += 1;
        else if (read.text[read.at] !== close) fail(`expected , or ${close}`, line);
      }
    }
    return flowText(read, ",]}", line);
  };

  const flowText = (read, stops, line) => {
    const char = read.text[read.at];
    if (char === '"' || char === "'") {
      const found = scanQuoted(read.text, read.at);
      if (!found) fail("a quoted text that does not end", line);
      read.at = found.end;
      return found.text;
    }
    const begin = read.at;
    while (read.at < read.text.length && !stops.includes(read.text[read.at])) read.at += 1;
    const text = read.text.slice(begin, read.at).trim();
    return text === "" ? null : text;
  };

  if (next() && /^---(\s|$)/.test(lines[at])) {
    const tail = lines[at].slice(3).trim();
    if (tail === "" || tail.startsWith("#")) at += 1;
  }
  const root = block(0, 0);
  if (next()) fail(/^(---|\.\.\.)(\s|$)/.test(lines[at]) ? "a second document is not read" : "this line is not part of the document");
  return root;
}

// ---------------------------------------------------------------------------------------------------------------------------
// The shell, roughly: the programs a `run:` script starts. Quotes, `$(...)`, here-documents, pipes, lists, functions and the
// words of a block are read; a program that is made up when the script runs is dynamic.

const isAssignment = (word) => /^[A-Za-z_][A-Za-z0-9_]*\+?=/.test(word);
const isRedirect = (word) => /^[0-9]*(>|<|&>)/.test(word);
const isName = (word) => /^[A-Za-z0-9_./+:@~%,][A-Za-z0-9_./+:@~%,-]*$/.test(word);

function commandOf(words) {
  let at = 0;
  let wrapped = false;
  for (;;) {
    while (at < words.length) {
      const text = words[at].text;
      if (isRedirect(text)) at += /^[0-9]*[<>&-]*$/.test(text) ? 2 : 1;
      else if (isAssignment(text)) at += 1;
      else if (!wrapped && TABLE.keywords.includes(text)) at += 1;
      else break;
    }
    const word = words[at];
    if (!word) return null;
    const name = word.text;
    if (!wrapped && (["for", "select", "function", "case"].includes(name) || TABLE.closers.includes(name) || name.endsWith("()") || name.startsWith("(("))) return null;
    const wrapper = TABLE.wrappers.find((entry) => entry.name === name);
    if (!wrapper) break;
    at += 1;
    let duration = false;
    while (at < words.length) {
      const text = words[at].text;
      if (wrapper.withValue.includes(text)) at += 2;
      else if (text.startsWith("-") && text.length > 1) at += 1;
      else if (name === "env" && isAssignment(text)) at += 1;
      else if ((name === "timeout" || name === "gtimeout") && !duration && /^[0-9$]/.test(text)) {
        duration = true;
        at += 1;
      } else break;
    }
    if (at >= words.length) return { program: name, args: [], kind: "program" };
    wrapped = true;
  }
  const word = words[at];
  if (!word) return null;
  const args = words.slice(at + 1).map((entry) => entry.text);
  if (word.dynamic || word.text === "eval") return { program: word.raw, args, kind: "dynamic" };
  if (TABLE.builtins.includes(word.text)) return { program: word.text, args, kind: "builtin" };
  return isName(word.text) ? { program: word.text, args, kind: "program" } : null;
}

// The functions a script defines: `name() {` and `function name {`.
function definedFunctions(script) {
  const names = new Set();
  for (const line of script.split("\n")) {
    const found = /^\s*(?:function\s+([A-Za-z0-9_.:-]+)\s*(?:\(\s*\))?\s*\{?|([A-Za-z0-9_.:-]+)\s*\(\s*\))/.exec(line);
    const name = found?.[1] ?? found?.[2];
    if (name) names.add(name);
  }
  return names;
}

// The commands of a bash script, in the order they stand: { program, args, kind } with kind program, builtin or dynamic.
export function scriptCommands(script, depth = 0) {
  const found = [];
  if (script.length > LIMITS.script) return [{ program: "<script too large>", args: [], kind: "dynamic" }];
  const functions = definedFunctions(script);
  scan(script, found, depth);
  return found.map((command) => (command.kind === "program" && functions.has(command.program) ? { ...command, kind: "builtin" } : command));
}

function scan(script, found, depth) {
  const text = script;
  let at = 0;
  let words = [];
  const pending = [];
  const cases = [];
  const inTest = () => {
    const open = words.map((word) => word.text).lastIndexOf("[[");
    return open >= 0 && !words.slice(open + 1).some((word) => word.text === "]]");
  };
  const finish = () => {
    const taken = words;
    words = [];
    if (taken.length === 0) return;
    const first = taken[0].text;
    if (first === "case" && taken.some((word) => word.text === "in")) {
      cases.push(true);
      return;
    }
    if (first === "esac") {
      cases.pop();
      return;
    }
    if (cases[cases.length - 1] === true) return;
    const command = commandOf(taken);
    if (command && found.length < LIMITS.commands) found.push(command);
  };
  // `$(...)` or `<(...)`: the index of the `)` that closes the `(` at `open`, or the end of the text.
  const matching = (open) => {
    let level = 0;
    for (let index = open; index < text.length; index += 1) {
      const char = text[index];
      if (char === "\\") index += 1;
      else if (char === "'") index = text.indexOf("'", index + 1) < 0 ? text.length : text.indexOf("'", index + 1);
      else if (char === '"') {
        for (index += 1; index < text.length && text[index] !== '"'; index += 1) if (text[index] === "\\") index += 1;
      } else if (char === "(") level += 1;
      else if (char === ")") {
        level -= 1;
        if (level === 0) return index;
      }
    }
    return text.length;
  };
  const substitution = (open, into) => {
    const close = matching(open);
    if (depth < 5) scan(text.slice(open + 1, close), found, depth + 1);
    into.text += "(...)";
    at = Math.min(close + 1, text.length);
  };
  const expansion = (into) => {
    const char = text[at];
    if (char === "`") {
      const close = text.indexOf("`", at + 1);
      const end = close < 0 ? text.length : close;
      if (depth < 5) scan(text.slice(at + 1, end), found, depth + 1);
      into.text += "`...`";
      at = Math.min(end + 1, text.length);
    } else if (text[at + 1] === "(" && text[at + 2] === "(") {
      into.text += "$";
      at = Math.min(matching(at + 1) + 1, text.length);
    } else if (text[at + 1] === "(") {
      into.text += "$";
      substitution(at + 1, into);
    } else if (text[at + 1] === "{") {
      const close = text.indexOf("}", at);
      into.text += "${...}";
      at = close < 0 ? text.length : close + 1;
    } else {
      into.text += "$";
      at += 1;
    }
  };
  const word = () => {
    const begin = at;
    const into = { text: "" };
    let dynamic = false;
    while (at < text.length) {
      const char = text[at];
      if (" \t\n\r;|)".includes(char)) break;
      if (char === "&" && text[at + 1] !== ">" && !/[<>]$/.test(into.text)) break;
      if (char === "(" && !/[<>]$/.test(into.text)) break;
      if (char === "\\") {
        if (text[at + 1] !== "\n") into.text += text[at + 1] ?? "";
        at += 2;
      } else if (char === "'") {
        const close = text.indexOf("'", at + 1);
        const end = close < 0 ? text.length : close;
        into.text += text.slice(at + 1, end);
        at = Math.min(end + 1, text.length);
      } else if (char === '"') {
        at += 1;
        while (at < text.length && text[at] !== '"') {
          if (text[at] === "\\") {
            if (text[at + 1] !== "\n") into.text += text[at + 1] ?? "";
            at += 2;
          } else if (text[at] === "$" || text[at] === "`") {
            dynamic = true;
            expansion(into);
          } else {
            into.text += text[at];
            at += 1;
          }
        }
        at += 1;
      } else if (char === "$" || char === "`") {
        dynamic = true;
        expansion(into);
      } else if ((char === "<" || char === ">") && text[at + 1] === "(") {
        into.text += char;
        substitution(at + 1, into);
      } else {
        into.text += char;
        at += 1;
      }
    }
    at = Math.min(at, text.length);
    const raw = text.slice(begin, at);
    if (raw.startsWith("<<") && !raw.startsWith("<<<")) {
      let delimiter = raw.replace(/^<<-?/, "").replace(/^['"]|['"]$/g, "");
      if (delimiter === "") delimiter = /^[ \t]*([^\s;|&()]+)/.exec(text.slice(at))?.[1]?.replace(/^['"]|['"]$/g, "") ?? "";
      if (delimiter !== "") pending.push({ delimiter, strip: raw.startsWith("<<-") });
    }
    words.push({ raw, text: into.text, dynamic: dynamic || raw.includes("${{") });
  };
  const skipHereDocuments = () => {
    while (pending.length > 0) {
      const { delimiter, strip } = pending.shift();
      while (at < text.length) {
        const end = text.indexOf("\n", at);
        const line = text.slice(at, end < 0 ? text.length : end);
        at = end < 0 ? text.length : end + 1;
        if ((strip ? line.replace(/^\t+/, "") : line) === delimiter) break;
      }
    }
  };

  while (at < text.length && found.length < LIMITS.commands) {
    const char = text[at];
    if (char === " " || char === "\t" || char === "\r") at += 1;
    else if (char === "\\" && text[at + 1] === "\n") at += 2;
    else if (char === "\n") {
      at += 1;
      finish();
      skipHereDocuments();
    } else if (char === "#") {
      while (at < text.length && text[at] !== "\n") at += 1;
    } else if (char === ";") {
      const double = text[at + 1] === ";" || text[at + 1] === "&";
      at += double ? 2 : 1;
      finish();
      if (double && cases.length > 0) cases[cases.length - 1] = true;
    } else if ((char === "&" || char === "|" || char === "(" || char === ")") && inTest()) at += 1;
    else if (char === "(" && words.length > 0 && /^[A-Za-z_][A-Za-z0-9_]*\+?=$/.test(words[words.length - 1].text)) {
      // an array: `NAME=( a b )` holds data, not commands
      at = Math.min(matching(at) + 1, text.length);
    } else if (char === "&" && text[at + 1] === "&") {
      at += 2;
      finish();
    } else if (char === "|") {
      at += text[at + 1] === "|" || text[at + 1] === "&" ? 2 : 1;
      finish();
    } else if (char === "&" && text[at + 1] === ">") word();
    else if (char === "&") {
      at += 1;
      finish();
    } else if (char === "(" && text[at + 1] === "(" && words.every((entry) => TABLE.keywords.includes(entry.text) || entry.text === "for")) {
      // `(( i++ ))` is arithmetic, not a command
      at = Math.min(matching(at) + 1, text.length);
    } else if (char === "(" || char === ")") {
      at += 1;
      if (words[0]?.text === "case" && words.some((entry) => entry.text === "in")) {
        words = [];
        cases.push(false);
      } else if (char === ")" && cases[cases.length - 1] === true) {
        words = [];
        cases[cases.length - 1] = false;
      } else {
        finish();
      }
    } else word();
  }
  finish();
}

// The `$GITHUB_*` and `$RUNNER_*` variables of a script that a node does not set. A variable with a default is not one.
export function githubVariables(script) {
  const out = [];
  for (const found of script.matchAll(/\$(\{)?([A-Z0-9_]+)(\})?/g)) {
    const [, open, name, close] = found;
    const github = TABLE.github.variablePrefixes.some((prefix) => name.startsWith(prefix));
    if (github && (!open || close) && !TABLE.github.providedVariables.includes(name) && !out.includes(name)) out.push(name);
  }
  return out;
}

// What a name in `${{ }}` asks of a run, or null for what the job has itself.
export function classify(reference) {
  const parts = reference.split(".");
  const first = parts[0].toLowerCase();
  if (first === "needs") return null;
  if (first === "github") {
    const known = TABLE.github.providedContext.includes((parts[1] ?? "").toLowerCase()) && parts.length === 2;
    return known ? null : { kind: "context", what: reference };
  }
  const marker = TABLE.github.references.find(([name]) => name === first);
  if (!marker) return null;
  if (marker[1] === "secret") return parts[1] ? { kind: "secret", what: parts[1] } : null;
  return { kind: "context", what: reference };
}

// What a `${{ }}` expression is worth when its parts are known, as for a run of azci: `a && b || c` with a known and false is c, and
// b is not read. UNKNOWN is a value that is made up when the run starts. Only what the expressions of workflows use is read:
// strings, numbers, names, `!`, `==`, `!=`, `&&`, `||`, parentheses and calls (a call is unknown).
const UNKNOWN = Symbol("unknown");
const truthy = (value) => !(value === "" || value === false || value === null || value === 0 || value === "0");

function evaluate(source, get) {
  const tokens = [];
  const lexer = /\s*(?:('(?:[^']|'')*')|(\d+(?:\.\d+)?)|(&&|\|\||==|!=|<=|>=|<|>|!|\(|\)|,)|([A-Za-z_][A-Za-z0-9_-]*(?:\.[A-Za-z0-9_*-]+)*))/y;
  for (lexer.lastIndex = 0; lexer.lastIndex < source.length; ) {
    if (/^\s*$/.test(source.slice(lexer.lastIndex))) break;
    const found = lexer.exec(source);
    if (!found) return UNKNOWN;
    tokens.push({ string: found[1], number: found[2], symbol: found[3], name: found[4] });
  }
  let at = 0;
  const symbol = (want) => tokens[at]?.symbol === want;
  const or = () => {
    let left = and();
    while (symbol("||")) {
      at += 1;
      const right = and();
      left = left === UNKNOWN ? UNKNOWN : truthy(left) ? left : right;
    }
    return left;
  };
  const and = () => {
    let left = equal();
    while (symbol("&&")) {
      at += 1;
      const right = equal();
      left = left === UNKNOWN ? UNKNOWN : truthy(left) ? right : left;
    }
    return left;
  };
  const equal = () => {
    let left = not();
    while (symbol("==") || symbol("!=")) {
      const negate = tokens[at].symbol === "!=";
      at += 1;
      const right = not();
      left = left === UNKNOWN || right === UNKNOWN ? UNKNOWN : (String(left).toLowerCase() === String(right).toLowerCase()) !== negate;
    }
    return left;
  };
  const not = () => {
    if (symbol("!")) {
      at += 1;
      const inner = not();
      return inner === UNKNOWN ? UNKNOWN : !truthy(inner);
    }
    return primary();
  };
  const primary = () => {
    const token = tokens[at];
    if (!token) throw new Error("the expression ends too soon");
    at += 1;
    if (token.string !== undefined) return token.string.slice(1, -1).replace(/''/g, "'");
    if (token.number !== undefined) return Number(token.number);
    if (token.symbol === "(") {
      const inner = or();
      if (!symbol(")")) throw new Error("a ( that is not closed");
      at += 1;
      return inner;
    }
    if (token.name === undefined) throw new Error("a name was expected");
    if (symbol("(")) {
      at += 1;
      while (!symbol(")")) {
        or();
        if (symbol(",")) at += 1;
        else if (!symbol(")")) throw new Error("a ( that is not closed");
      }
      at += 1;
      return UNKNOWN;
    }
    const word = token.name.toLowerCase();
    if (word === "true") return true;
    if (word === "false") return false;
    if (word === "null") return null;
    return get(token.name);
  };
  try {
    const result = or();
    return at === tokens.length ? result : UNKNOWN;
  } catch {
    return UNKNOWN;
  }
}

// What a run of azci knows of the names in an expression. For what a step reads (`event`): the event is a push, as `azci check`
// judges a file without an event, and the inputs of the event are empty. For an `if:` the event is not known, so only what the file
// itself says counts (`if: false`, the cell of the matrix, the system of the runner). Every other name is made up when the run starts.
function factsOf(cell, platform, event) {
  const system = { linux: "Linux", mac: "macOS", windows: "Windows" }[platform];
  return (name) => {
    const lower = name.toLowerCase();
    if (event && lower === "github.event_name") return "push";
    if (event && lower.startsWith("github.event.inputs.")) return "";
    if (lower.startsWith("matrix.") && Object.hasOwn(cell, name.slice(7))) return cell[name.slice(7)];
    if (lower === "runner.os" && system) return system;
    return UNKNOWN;
  };
}

// The GitHub-only names in the `${{ }}` of a text: those that the expression needs and a run does not know.
function referencesOf(source, facts) {
  const out = [];
  for (const expression of source.matchAll(/\$\{\{([\s\S]*?)\}\}/g)) {
    if (evaluate(expression[1], facts) !== UNKNOWN) continue;
    const bare = expression[1].replace(/'(?:[^']|'')*'/g, " ");
    for (const reference of bare.matchAll(/[A-Za-z_][A-Za-z0-9_-]*(?:\.[A-Za-z0-9_*-]+)*/g)) {
      if (facts(reference[0]) !== UNKNOWN) continue;
      const found = classify(reference[0]);
      if (found && !out.some((entry) => entry.what === found.what)) out.push(found);
    }
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------------------
// The tools of the store, from GET /v1/index.json: a name stands once, with the newest version.

function newer(a, b) {
  const left = a.split(/[^0-9]+/).filter(Boolean).map(Number);
  const right = b.split(/[^0-9]+/).filter(Boolean).map(Number);
  for (let i = 0; i < Math.max(left.length, right.length); i += 1) {
    if ((left[i] ?? 0) !== (right[i] ?? 0)) return (left[i] ?? 0) > (right[i] ?? 0);
  }
  return a > b;
}

export function storeOf(index) {
  const tools = new Map();
  const rows = Array.isArray(index?.tools) ? index.tools.slice(0, LIMITS.tools) : [];
  for (const row of rows) {
    if (typeof row?.name !== "string" || typeof row.version !== "string" || row.target === "manifest" || row.target === "manifest.sig") continue;
    if (!tools.has(row.name) || newer(row.version, tools.get(row.name))) tools.set(row.name, row.version);
  }
  return { tools };
}

// ---------------------------------------------------------------------------------------------------------------------------
// One finding says what one thing of a job needs: kind ok, native, tool, github or unsure.

const found = (kind, what, note, extra = {}) => ({ kind, what, note, ...extra });

// A thing that cannot run in WASM: a machine of its own (another system, a kernel, a display), else a tool that is not there.
function blocked(what, note) {
  const text = `${what} ${note}`.toLowerCase();
  const own = TABLE.needsNativeNode;
  const needsMachine = [...own.osSdkNotes, ...own.kernelNotes, ...own.graphicsWords].some((word) => text.includes(word));
  return found(needsMachine ? "native" : "tool", what, note);
}

function toolFinding(name, program, store) {
  if (!store) return found("unsure", program, `the list of the store could not be loaded, so ${name} is not checked`);
  const version = store.tools.get(name);
  return version === undefined ? found("tool", program, `tool ${name} is not in the store`) : found("ok", program, "", { tool: { name, version } });
}

function programFinding(name, store) {
  const native = TABLE.native.find(([program]) => program === name);
  if (native) return found("native", name, native[1]);
  const gone = TABLE.unavailable.find(([program]) => program === name);
  if (gone) return blocked(name, gone[1]);
  if (TABLE.needsNativeNode.browsers.includes(name)) return found("native", name, "a browser or a display cannot run in WASM");
  if (name === "rustup") {
    const answers = ["rustc", "cargo"].map((tool) => toolFinding(tool, name, store));
    return answers.find((answer) => answer.kind !== "ok") ?? { ...answers[0], tools: answers.map((answer) => answer.tool) };
  }
  if (name === "docker" || name === "podman") return found("unsure", name, "azci runs the command of an image it knows with its own tools: azci check says whether it knows this one");
  const provided = TABLE.provides.find(([tool, programs]) => tool === name || programs.includes(name))?.[0];
  if (store?.tools.has(name)) return toolFinding(name, name, store);
  if (provided !== undefined) return toolFinding(provided, name, store);
  return store ? found("tool", name, "no tool provides it") : found("unsure", name, "the list of the store could not be loaded, so it is not checked");
}

// The word that names what a command does: the first that is not an option.
function firstWord(args) {
  for (let i = 0; i < args.length; i += 1) {
    if (TABLE.network.optionsWithValue.includes(args[i])) i += 1;
    else if (!args[i].startsWith("-")) return args[i];
  }
  return undefined;
}

// The subcommand of cargo: `cargo +nightly -Z x build` is build.
function cargoSub(args) {
  for (let i = 0; i < args.length; i += 1) {
    if (TABLE.cargoTakesValue.includes(args[i])) i += 1;
    else if (!args[i].startsWith("-") && !args[i].startsWith("+")) return args[i];
  }
  return undefined;
}

// What a command needs the network for, in a few words, or null: as `network_of` in ready.rs.
function networkOf(command) {
  const program = command.program.split("/").pop();
  const args = command.args;
  if (TABLE.network.always.includes(program)) return program;
  const words = (name) => TABLE.network.words.find(([names]) => names.includes(name))?.[1] ?? [];
  const has = (...list) => args.some((arg) => list.includes(arg));
  if (program.startsWith("python")) {
    const at = args.indexOf("-m");
    const sub = at >= 0 && (args[at + 1] === "pip" || args[at + 1] === "ensurepip") ? firstWord(args.slice(at + 2)) : undefined;
    return sub !== undefined && words("pip").includes(sub) ? `pip ${sub}` : null;
  }
  if (program === "git") {
    const sub = firstWord(args);
    if (sub === undefined) return null;
    if (words("git").includes(sub)) return `git ${sub}`;
    if (sub === "submodule" && has("update", "sync")) return "git submodule update";
    if (sub === "lfs" && has("pull", "fetch", "push")) return "git lfs";
    return sub === "remote" && has("update") ? "git remote update" : null;
  }
  if (program === "cargo") {
    const sub = cargoSub(args);
    return sub !== undefined && words("cargo").includes(sub) ? `cargo ${sub}` : null;
  }
  if (program === "rustup") {
    const sub = firstWord(args);
    const adds = has("add", "install", "update");
    return ["update", "install", "self"].includes(sub) || (["toolchain", "target", "component"].includes(sub) && adds) ? `rustup ${sub}` : null;
  }
  const sub = firstWord(args);
  return sub !== undefined && words(program).includes(sub) ? `${program} ${sub}` : null;
}

function commandFindings(command, store, depth) {
  const reach = commandFindingsOf(command, store, depth);
  const base = command.program.split("/").pop();
  const known = TABLE.native.some(([name]) => name === base) || TABLE.unavailable.some(([name]) => name === base);
  const network = command.kind === "program" && !known ? networkOf(command) : null;
  return network ? [...reach, found("native", network, `starts ${network}, and the guest of a job has no network of its own`)] : reach;
}

function commandFindingsOf(command, store, depth) {
  const base = command.program.split("/").pop();
  if (command.kind === "builtin") {
    if ((command.program === "source" || command.program === ".") && command.args[0] && !command.args[0].includes("$")) {
      return [found("unsure", command.args[0], "a script of the checkout: azci check reads it")];
    }
    return [];
  }
  if (command.kind === "dynamic") return [found("unsure", command.program, "the program is made up when the script runs")];
  if (command.program.includes("/") && !command.program.startsWith("/")) {
    return [found("unsure", command.program, "a file of the checkout: azci check reads it")];
  }
  if (base === "cargo") return cargoFindings(command, store);
  if ((base === "bash" || base === "sh") && command.args.includes("-c")) {
    const inner = command.args[command.args.indexOf("-c") + 1];
    if (inner !== undefined && depth < 5) return [programFinding(base, store), ...scriptFindings(inner, store, depth + 1)];
  }
  const script = (base === "bash" || base === "sh") && command.args.find((arg) => !arg.startsWith("-"));
  if (script) return [programFinding(base, store), found("unsure", script, "a script of the checkout: azci check reads it")];
  return [programFinding(base, store)];
}

// `cargo build` is cargo; `cargo fmt` also needs rustfmt; any other word is the program cargo-<word>, which is a tool of the
// store or a crate that the job installed.
function cargoFindings(command, store) {
  const out = [programFinding("cargo", store)];
  const args = command.args;
  const sub = cargoSub(args);
  if (sub === "install") {
    const crates = args.slice(args.indexOf("install") + 1).filter((arg) => !arg.startsWith("-"));
    out.push(found("ok", "cargo install", "", { installs: crates }));
  }
  const needs = TABLE.cargoNeeds.find(([name]) => name === sub);
  if (needs) out.push(programFinding(needs[1], store));
  else if (sub !== undefined && !TABLE.cargoOwn.includes(sub)) {
    const program = store?.tools.has(sub) ? programFinding(sub, store) : programFinding(`cargo-${sub}`, store);
    out.push({ ...program, cargoProgram: `cargo-${sub}` });
  }
  return out;
}

function scriptFindings(script, store, depth = 0) {
  return scriptCommands(script, depth).flatMap((command) => commandFindings(command, store, depth));
}

function actionFinding(action, store) {
  if (action.startsWith("./")) return [found("unsure", action, "an action of the checkout: azci check reads it")];
  if (action.startsWith("docker://")) return [found("native", action, "unsupported: docker")];
  const rule = TABLE.actions.find((entry) => action === entry.name || action.startsWith(`${entry.name}/`));
  if (!rule) return [found("tool", action, "an action from the marketplace: no known replacement")];
  if (rule.rule === "builtin") return [found("ok", action, `built in: ${rule.note}`)];
  if (rule.rule === "native") return [found("native", action, rule.note)];
  if (rule.rule === "missing") return [blocked(action, rule.note)];
  return rule.tools.map((tool) => toolFinding(tool, action, store));
}

// ---------------------------------------------------------------------------------------------------------------------------
// The jobs of a file: the matrix, the runner, the steps.

const isMap = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const text = (value) => (typeof value === "string" ? value : value === null || value === undefined ? "" : isMap(value) || Array.isArray(value) ? JSON.stringify(value) : String(value));
const fillMatrix = (source, cell) => source.replace(/\$\{\{\s*matrix\.([A-Za-z_][A-Za-z0-9_-]*)\s*\}\}/g, (all, name) => (Object.hasOwn(cell, name) ? cell[name] : all));

// The cells of a matrix: the product of its lists, less `exclude`, with `include` added; at most LIMITS.cells.
function cellsOf(strategy, diagnostics, key) {
  const matrix = strategy?.matrix;
  if (!isMap(matrix)) return { cells: [{}], open: typeof matrix === "string" };
  const axes = Object.entries(matrix).filter(([name, list]) => name !== "include" && name !== "exclude" && Array.isArray(list));
  const open = Object.entries(matrix).some(([name, list]) => name !== "include" && name !== "exclude" && !Array.isArray(list));
  let cells = [{}];
  for (const [name, list] of axes) {
    if (cells.length * list.length > LIMITS.cells) {
      diagnostics.push(`${key}: the matrix has more than ${LIMITS.cells} cells: the first ${LIMITS.cells} are read`);
      cells = cells.flatMap((cell) => list.map((item) => ({ ...cell, [name]: text(item) }))).slice(0, LIMITS.cells);
    } else {
      cells = cells.flatMap((cell) => list.map((item) => ({ ...cell, [name]: text(item) })));
    }
  }
  const excludes = Array.isArray(matrix.exclude) ? matrix.exclude.filter(isMap) : [];
  cells = cells.filter((cell) => !excludes.some((entry) => Object.keys(entry).every((name) => cell[name] === text(entry[name]))));
  // an entry of `include` is added to every cell that has its values for the names of the axes; it makes a cell of its own when
  // there is none, and when the matrix has only `include`
  const names = axes.map(([name]) => name);
  if (names.length === 0) cells = [];
  for (const entry of Array.isArray(matrix.include) ? matrix.include.filter(isMap) : []) {
    const given = Object.fromEntries(Object.entries(entry).map(([name, item]) => [name, text(item)]));
    const hits = names.length === 0 ? [] : cells.filter((cell) => names.every((name) => !Object.hasOwn(given, name) || cell[name] === given[name]));
    if (hits.length > 0) for (const cell of hits) Object.assign(cell, given);
    else if (cells.length < LIMITS.cells) cells.push(given);
  }
  return { cells: cells.length > 0 ? cells : [{}], open };
}

function platformOf(labels) {
  let os = "unknown";
  for (const label of labels) {
    const lower = label.toLowerCase();
    if (lower.startsWith("ubuntu") || lower === "linux") os = "linux";
    else if (lower.startsWith("windows")) os = "windows";
    else if (lower.startsWith("macos")) os = "mac";
  }
  return os;
}

function labelsOf(runsOn, cell) {
  const list = Array.isArray(runsOn) ? runsOn : isMap(runsOn) ? (Array.isArray(runsOn.labels) ? runsOn.labels : [runsOn.labels]) : [runsOn];
  return list.filter((item) => item !== null && item !== undefined).map((item) => fillMatrix(text(item), cell));
}

const cellName = (cell) => Object.values(cell).join(", ");

// Whether an `if:` is false for a run: the expression has a known value, and it is false.
function leftOut(condition, facts) {
  if (condition === undefined || condition === null) return false;
  const source = text(condition);
  const whole = /^\s*\$\{\{([\s\S]*)\}\}\s*$/.exec(source);
  const value = evaluate(whole ? whole[1] : source, facts);
  return value !== UNKNOWN && !truthy(value);
}

// The `${{ }}` references and the `$GITHUB_*` variables in some text, as findings.
function marks(source, withVariables, facts) {
  const out = referencesOf(source, facts).map((entry) =>
    entry.kind === "secret"
      ? found("github", `secrets.${entry.what}`, "a secret that only the repository on GitHub holds")
      : found("github", entry.what, "a GitHub context that a run of azci does not have"),
  );
  if (withVariables) for (const name of githubVariables(source)) out.push(found("github", `$${name}`, "a variable that only GitHub sets"));
  return out;
}

function stepLabel(step) {
  const raw = typeof step.name === "string" && step.name !== "" ? step.name : typeof step.run === "string" ? (step.run.split("\n").map((line) => line.trim()).find(Boolean) ?? "") : typeof step.uses === "string" ? `uses ${step.uses}` : "";
  const flat = raw.split(/\s+/).filter(Boolean).join(" ");
  return flat.length > 60 ? `${flat.slice(0, 60)}...` : flat;
}

// The findings of one step in one cell.
function stepFindings(step, cell, platform, store, memo) {
  const out = [];
  const facts = factsOf(cell, platform, true);
  const env = isMap(step.env) ? Object.values(step.env).map(text) : [];
  for (const value of env) out.push(...marks(fillMatrix(value, cell), false, facts));
  if (isMap(step.with)) for (const value of Object.values(step.with)) out.push(...marks(fillMatrix(text(value), cell), false, facts));
  if (typeof step.uses === "string") {
    const action = fillMatrix(step.uses, cell).split("@")[0];
    if (action.startsWith("actions/checkout") && isMap(step.with)) {
      const repository = text(step.with.repository);
      const submodules = text(step.with.submodules);
      const checkout = repository !== "" ? `checkout of ${repository}` : submodules !== "" && submodules !== "false" ? "checkout of the submodules" : "";
      if (checkout) out.push(found("native", checkout, `starts ${checkout}, and the guest of a job has no network of its own`));
    }
    const key = `uses\0${action}`;
    if (!memo.has(key)) memo.set(key, actionFinding(action, store));
    out.push(...memo.get(key));
  } else if (typeof step.run === "string") {
    const script = fillMatrix(step.run, cell);
    out.push(...marks(script, true, facts));
    const shell = typeof step.shell === "string" ? step.shell.split(/\s+/)[0] : "bash";
    if (platform === "windows") {
      // the job is judged by its runner; its PowerShell scripts are not read here
    } else if (shell === "bash" || shell === "sh") {
      const key = `run\0${script}`;
      if (!memo.has(key)) memo.set(key, scriptFindings(script, store));
      out.push(...memo.get(key));
    } else if (shell === "python" || shell === "python3") {
      out.push(programFinding("python", store));
    } else {
      out.push(found("unsure", shell, "this page reads bash scripts only"));
    }
  }
  return out;
}

// A job of the file: its cells, and for each of them the runner and the steps. Findings that are the same in every cell stand once.
function jobReport(key, job, store, context) {
  const { diagnostics } = context;
  const name = typeof job.name === "string" && job.name !== "" ? job.name : key;
  const { cells, open } = cellsOf(job.strategy, diagnostics, key);
  const blockers = new Map();
  const tools = new Map();
  let installed = new Set();
  // `where` is the index of the cell, or -1 for what holds for every cell of the job
  const add = (where, step, label, given) => {
    for (const crate of given.installs ?? []) installed.add(crate);
    const finding = installed.has(given.cargoProgram) ? found("unsure", given.cargoProgram, "installed by cargo install in the job; whether it builds for WASM is not known") : given;
    if (finding.tool) tools.set(finding.tool.name, finding.tool.version);
    for (const tool of finding.tools ?? []) tools.set(tool.name, tool.version);
    if (finding.kind === "ok") return;
    const id = [step ?? "", finding.kind, finding.what, finding.note].join("\0");
    const entry = blockers.get(id) ?? { step: step === null ? null : step + 1, label, kind: finding.kind, what: finding.what, note: finding.note, cells: new Set() };
    entry.cells.add(where);
    blockers.set(id, entry);
  };
  if (open) add(-1, null, "", found("unsure", "strategy.matrix", "the matrix is made up when the run starts: only one cell is read"));
  if (typeof job.uses === "string") add(-1, null, "", found("unsure", job.uses, "a reusable workflow: its jobs are in another file"));
  if (job.services !== undefined) add(-1, null, "", found("native", "services", "unsupported: docker"));
  if (job.container !== undefined) add(-1, null, "", found("unsure", "container", "azci check says whether it knows the image"));
  for (const value of [...(isMap(context.env) ? Object.values(context.env) : []), ...(isMap(job.env) ? Object.values(job.env) : [])]) {
    for (const finding of marks(text(value), false, factsOf({}, "unknown", true))) add(-1, null, "", finding);
  }
  const steps = Array.isArray(job.steps) ? job.steps : [];
  let stepsRead = steps;
  if (steps.length > LIMITS.steps) {
    diagnostics.push(`${key}: more than ${LIMITS.steps} steps: the first ${LIMITS.steps} are read`);
    stepsRead = steps.slice(0, LIMITS.steps);
  }
  let left = 0;
  for (const [where, cell] of cells.entries()) {
    installed = new Set();
    const labels = labelsOf(job["runs-on"], cell);
    const platform = platformOf(labels);
    const runner = labels.join(", ");
    if (leftOut(job.if, factsOf(cell, "unknown", false))) {
      left += 1;
      continue;
    }
    if (typeof job.uses === "string") {
      // a reusable workflow has no runner of its own
    } else if (platform === "mac") add(where, null, "", found("native", `runs-on ${runner}`, "a Mac node that allows native steps"));
    else if (platform === "windows") add(where, null, "", found("native", `runs-on ${runner}`, "no Windows node: a job that tests Windows needs a Windows machine"));
    else if (platform === "unknown") add(where, null, "", found("unsure", `runs-on ${runner || "(none)"}`, "runs-on is not known before the run"));
    stepsRead.forEach((step, index) => {
      if (!isMap(step) || leftOut(step.if, factsOf(cell, platform, false))) return;
      context.work += 1;
      if (context.work > LIMITS.work) {
        context.stopped = true;
        return;
      }
      for (const finding of stepFindings(step, cell, platform, store, context.memo)) add(where, index, stepLabel(step), finding);
    });
  }
  const kinds = new Set([...blockers.values()].map((entry) => entry.kind));
  const state = left === cells.length ? "skipped" : (ORDER.find((kind) => kinds.has(kind)) ?? "ready");
  const needs = typeof job.needs === "string" ? [job.needs] : Array.isArray(job.needs) ? job.needs.map(text) : [];
  const statusCheck = /\b(always|failure|cancelled)\s*\(/.test(text(job.if));
  const list = [...blockers.values()].map((entry) => ({
    ...entry,
    cells: entry.cells.has(-1) || entry.cells.size === cells.length ? [] : [...entry.cells].map((where) => cellName(cells[where])),
  }));
  return { key, name, cells: cells.length, state, blockers: list, tools: [...tools].map(([toolName, version]) => ({ name: toolName, version })), needs, statusCheck };
}

// The answer for a workflow file: { jobs, diagnostics, tools }. `store` comes from storeOf, or is null when the list could not be
// loaded. A file that cannot be read has no jobs and a diagnostic.
export function checkWorkflow(source, store) {
  const diagnostics = [];
  const report = { jobs: [], diagnostics, store: store ? store.tools.size : null };
  if (source.length > LIMITS.bytes) {
    diagnostics.push(`the file is larger than ${LIMITS.bytes >> 20} MiB: it is not read`);
    return report;
  }
  let root;
  try {
    root = readYaml(source);
  } catch (error) {
    if (!(error instanceof YamlError)) throw error;
    diagnostics.push(`the file cannot be read: ${error.message}`);
    return report;
  }
  if (!isMap(root) || !isMap(root.jobs)) {
    diagnostics.push(isMap(root) ? "the file has no jobs: it is not a workflow" : "the file is not a workflow: it is not a mapping with jobs");
    return report;
  }
  const keys = Object.keys(root.jobs);
  if (keys.length > LIMITS.jobs) diagnostics.push(`more than ${LIMITS.jobs} jobs: the first ${LIMITS.jobs} are read`);
  const context = { diagnostics, env: root.env, memo: new Map(), work: 0, stopped: false };
  for (const key of keys.slice(0, LIMITS.jobs)) {
    const job = root.jobs[key];
    if (!isMap(job)) {
      diagnostics.push(`${key}: the job is not a mapping: it is not read`);
      continue;
    }
    report.jobs.push(jobReport(key, job, store, context));
    if (context.stopped) {
      diagnostics.push(`more than ${LIMITS.work} steps in all: the rest of the file is not read`);
      break;
    }
  }
  // a job that needs a job that is left out is left out too, unless its own `if:` names a status function
  for (let pass = 0; pass < report.jobs.length; pass += 1) {
    const out = new Set(report.jobs.filter((job) => job.state === "skipped").map((job) => job.key));
    let changed = false;
    for (const job of report.jobs) {
      if (job.state !== "skipped" && !job.statusCheck && job.needs.some((need) => out.has(need))) {
        job.state = "skipped";
        changed = true;
      }
    }
    if (!changed) break;
  }
  if (!store) diagnostics.push("the list of tools of the store could not be loaded: tools are not checked");
  return report;
}

// The sentences of one blocker.
export function blockerText(entry) {
  const where = entry.step === null ? "job: " : `step ${entry.step}${entry.label ? ` (${entry.label})` : ""}: `;
  const cells = entry.cells.length > 0 ? ` [${entry.cells.join("; ")}]` : "";
  return `${where}${entry.what}: ${entry.note}${cells}`;
}

export function summaryText(report) {
  const counts = new Map();
  for (const job of report.jobs) counts.set(job.state, (counts.get(job.state) ?? 0) + 1);
  const parts = ["ready", ...ORDER, "skipped"].filter((state) => counts.has(state)).map((state) => `${counts.get(state)} ${STATES[state]}`);
  return report.jobs.length === 0 ? "no jobs were read" : `${report.jobs.length} job${report.jobs.length === 1 ? "" : "s"}: ${parts.join(", ")}`;
}

// The answer as plain text, as the tests and the command line show it.
export function reportText(report) {
  const lines = [summaryText(report)];
  for (const diagnostic of report.diagnostics) lines.push(`note: ${diagnostic}`);
  for (const job of report.jobs) {
    lines.push("", `${job.key}: ${STATES[job.state]}${job.cells > 1 ? ` (${job.cells} cells)` : ""}`);
    for (const entry of job.blockers) lines.push(`  ${blockerText(entry)}`);
    if (job.tools.length > 0) lines.push(`  tools of the store: ${job.tools.map((tool) => `${tool.name} ${tool.version}`).join(", ")}`);
  }
  return `${lines.join("\n")}\n`;
}

// ---------------------------------------------------------------------------------------------------------------------------
// The page (check-page.mjs). Everything the file says goes in as text, never as markup.

export function showReport(doc, target, report) {
  const make = (tag, content, parent) => {
    const element = doc.createElement(tag);
    if (content !== undefined) element.textContent = content;
    parent.append(element);
    return element;
  };
  target.replaceChildren();
  make("p", summaryText(report), target);
  if (report.diagnostics.length > 0) {
    const list = make("ul", undefined, target);
    for (const diagnostic of report.diagnostics) make("li", diagnostic, list);
  }
  for (const job of report.jobs) {
    const section = make("section", undefined, target);
    make("h2", `${job.key}: ${STATES[job.state]}${job.cells > 1 ? ` (${job.cells} cells)` : ""}`, section);
    if (job.blockers.length > 0) {
      const list = make("ul", undefined, section);
      for (const entry of job.blockers) make("li", blockerText(entry), list);
    }
    if (job.tools.length > 0) make("p", `Tools of the store: ${job.tools.map((tool) => `${tool.name} ${tool.version}`).join(", ")}`, section);
  }
}

// The page: the file is read here, the list of the store is fetched once, and no other request leaves the page.
export function start(doc, fetcher = fetch) {
  const area = doc.getElementById("workflow");
  const file = doc.getElementById("file");
  const target = doc.getElementById("result");
  let store;
  const loaded = async () => {
    if (store === undefined) {
      try {
        const answer = await fetcher("/v1/index.json");
        store = answer.ok ? storeOf(await answer.json()) : null;
      } catch {
        store = null;
      }
    }
    return store;
  };
  const run = async () => {
    showReport(doc, target, checkWorkflow(area.value, await loaded()));
  };
  doc.getElementById("check").addEventListener("click", run);
  file.addEventListener("change", async () => {
    const chosen = file.files[0];
    if (!chosen) return;
    if (chosen.size > LIMITS.bytes) {
      area.value = "";
      showReport(doc, target, { jobs: [], diagnostics: [`the file is larger than ${LIMITS.bytes >> 20} MiB: it is not read`] });
      return;
    }
    area.value = await chosen.text();
    await run();
  });
}

if (typeof document !== "undefined" && document.getElementById("check-page")) start(document);
