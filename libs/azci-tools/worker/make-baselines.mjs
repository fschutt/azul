// make-baselines.mjs sh|ps1
//
// The install scripts pick the build of a program that fits the processor: the manifest lists one file for each baseline of
// x86_64 (x86-64-v2, x86-64-v3, x86-64-v4), and the script takes the best one that the processor runs. The baselines and the
// names of their features exist once, as the statics BASELINES and FEATURES of libs/azci/src/artifact.rs. This script reads
// them from there and prints the part of a script that holds them:
//
//   sh    the part of install.sh: the baselines of x86_64 with the flags of /proc/cpuinfo that each one needs, and the words
//         that sysctl gives the same features on an Intel Mac
//   ps1   the part of install.ps1: the same baselines with the numbers of IsProcessorFeaturePresent on Windows
//
// fill.sh calls it for the line that holds __BASELINES__ in a template. test.mjs and make-install-scripts.mjs import
// baselines() for the names. The Rust source is never run and never changed.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { literal, strings } from "./rust-literal.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
export const ARTIFACT = join(HERE, "..", "..", "azci", "src", "artifact.rs");

// The baselines of x86_64, the best first, as { name, needs: [linux names] }, and the features as { linux, mac, windows }.
export function baselines(file = ARTIFACT) {
  const text = readFileSync(file, "utf8");
  const features = literal("artifact.rs", text, "FEATURES").map((item) => {
    const { linux, mac, windows } = item?.fields ?? {};
    if (item?.name !== "Feature" || typeof linux !== "string" || typeof mac !== "string" || !Number.isInteger(windows)) {
      throw new Error(`artifact.rs: static FEATURES has an entry that is not a Feature: ${JSON.stringify(item)}`);
    }
    return { linux, mac, windows };
  });
  const names = new Set();
  for (const { linux, mac } of features) {
    if (!/^[a-z0-9_]+$/.test(linux) || !/^[A-Za-z0-9.]+$/.test(mac)) throw new Error(`artifact.rs: the feature ${linux}/${mac} has characters that a script cannot hold`);
    if (names.has(linux)) throw new Error(`artifact.rs: the feature ${linux} is there twice`);
    names.add(linux);
  }
  const all = literal("artifact.rs", text, "BASELINES").map((item) => {
    if (item?.name !== "Baseline") throw new Error(`artifact.rs: static BASELINES has an entry that is not a Baseline: ${JSON.stringify(item)}`);
    const { name, arch } = item.fields;
    const needs = strings("artifact.rs", "BASELINES", item.fields.needs);
    if (typeof name !== "string" || typeof arch !== "string") throw new Error("artifact.rs: a Baseline has no name or arch");
    for (const need of needs) if (!names.has(need)) throw new Error(`artifact.rs: the baseline ${name} needs ${need}, which FEATURES does not list`);
    return { name, arch, needs };
  });
  const x86 = all.filter((baseline) => baseline.arch === "x86_64");
  if (x86.length === 0) throw new Error("artifact.rs: BASELINES has no baseline of x86_64");
  for (const { name } of x86) if (!/^x86-64-v[0-9]+$/.test(name)) throw new Error(`artifact.rs: the baseline ${name} is not named x86-64-vN`);
  return { features, x86 };
}

const HEAD = "written from the tables of libs/azci/src/artifact.rs by libs/azci-tools/worker/make-baselines.mjs; change them there";

// The part of install.sh. It is bash 3.2 (the bash of macOS): no associative array.
export function shPart(table = baselines()) {
  const { features, x86 } = table;
  const lines = [
    `# ${HEAD}.`,
    "# BASELINES lists the baselines of x86_64, the best first.",
    `BASELINES="${x86.map((b) => b.name).join(" ")}"`,
    "# baseline_needs NAME prints the features that a processor needs for the baseline, in the names of /proc/cpuinfo.",
    "baseline_needs() {",
    '  case "$1" in',
    ...x86.map((b) => `    ${b.name}) echo "${b.needs.join(" ")}" ;;`),
    "    *) return 1 ;;",
    "  esac",
    "}",
    "# mac_feature WORD prints the name in /proc/cpuinfo of a word that sysctl gives on an Intel Mac. A word of no feature prints no line.",
    "mac_feature() {",
    '  case "$1" in',
    ...features.map((f) => `    ${f.mac}) echo ${f.linux} ;;`),
    "    *) return 0 ;;",
    "  esac",
    "}",
  ];
  return `${lines.join("\n")}\n`;
}

// The part of install.ps1. Windows has a call for some features only: a baseline is checked by those, and the run of the
// program after the download decides for the others.
export function ps1Part(table = baselines()) {
  const { features, x86 } = table;
  const code = (name) => features.find((f) => f.linux === name).windows;
  const lines = [
    `# ${HEAD}.`,
    "# $AzlinBaselines lists the baselines of x86_64, the best first. Probes holds (number for IsProcessorFeaturePresent, name of the feature).",
    "$AzlinBaselines = @(",
    ...x86.map((b) => {
      const probes = b.needs.filter((need) => code(need) !== 0).map((need) => `@(${code(need)}, '${need}')`);
      return `  @{ Name = '${b.name}'; Probes = @(${probes.join(", ")}) }`;
    }),
    ")",
  ];
  return `${lines.join("\n")}\n`;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [kind] = process.argv.slice(2);
  if (kind !== "sh" && kind !== "ps1") {
    console.error("usage: node make-baselines.mjs sh|ps1");
    process.exit(2);
  }
  process.stdout.write(kind === "sh" ? shPart() : ps1Part());
}
