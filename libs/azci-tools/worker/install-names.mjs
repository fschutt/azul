// install-names.mjs: the row of the tool store that a file name of the install source stands for.
//
//   GET /install/<program>/<program>-<platform>[-<level>][.exe]
//
// <platform> is one of the platforms of a manifest. <level> is the processor level of an x86_64 file (x86-64-v2 and up, the
// baselines of libs/azci/src/artifact.rs); the row of such a file has the level after its target.

// The target of a program row for each platform of a manifest.
const TARGETS = {
  "x86_64-linux": "x86_64-unknown-linux-musl",
  "aarch64-linux": "aarch64-unknown-linux-musl",
  "x86_64-macos": "x86_64-apple-darwin",
  "aarch64-macos": "aarch64-apple-darwin",
  "x86_64-windows": "x86_64-pc-windows-gnu",
  // the programs for a server: the mail server with its tool and the source of our build of it (libs/azci-tools/stalwart), azproxy, and
  // the app runner that belongs to azproxy
  "server-x86_64-linux": "server-x86_64-unknown-linux-musl",
  "server-aarch64-linux": "server-aarch64-unknown-linux-musl",
  "tool-x86_64-linux": "tool-x86_64-unknown-linux-musl",
  "tool-aarch64-linux": "tool-aarch64-unknown-linux-musl",
  "runner-x86_64-linux": "runner-x86_64-unknown-linux-musl",
  "runner-aarch64-linux": "runner-aarch64-unknown-linux-musl",
  // the program that carries out the signed orders of the owner of a server
  "root-x86_64-linux": "root-x86_64-unknown-linux-musl",
  "root-aarch64-linux": "root-aarch64-unknown-linux-musl",
  // what the app runner needs on a server that had none (libs/azci-tools/install/SERVER-FILES.md): the engine, and PHP for every CPU
  "engine-x86_64-linux": "engine-x86_64-unknown-linux-gnu",
  "engine-aarch64-linux": "engine-aarch64-unknown-linux-gnu",
  "package-php": "package-php",
  // PHP for the browsers of visitors, for `azproxy package` and `deploy`
  "package-php-browser": "package-php-browser",
  "licences": "licences",
  "source": "source",
};
// The platform of a file name and its processor level, if it has one: x86_64-linux-x86-64-v3 is (x86_64-linux, x86-64-v3).
const PLATFORM_NAME = /^(.+?)(?:-(x86-64-v[2-9]))?$/;

// The target of the row for the file `name` of `program`, or null when the name is no file of the source.
export function rowTarget(program, name) {
  if (!name.startsWith(`${program}-`)) return null;
  const named = PLATFORM_NAME.exec(name.slice(program.length + 1).replace(/\.exe$/, ""));
  const platform = named?.[1] ?? "";
  const level = named?.[2];
  if (!Object.hasOwn(TARGETS, platform) || name.endsWith(".exe") !== platform.endsWith("-windows")) return null;
  if (level !== undefined && !platform.startsWith("x86_64-")) return null;
  return level === undefined ? TARGETS[platform] : `${TARGETS[platform]}-${level}`;
}
