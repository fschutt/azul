// The small scripts of scripts/*.txt: "=== NAME", then PHP without its opening tag. expected.json holds what the native php of the same
// version prints (test/expect.mjs makes it).
export const SETTINGS = {
  display_errors: 1,
  log_errors: 0,
  html_errors: 0,
  error_reporting: 32767,
  output_buffering: 0,
  max_execution_time: 30,
  memory_limit: "128M",
  "date.timezone": "UTC",
  variables_order: "EGPCS",
};

export function readCases(text) {
  const cases = {};
  let name = null;
  for (const line of text.split("\n")) {
    const head = /^=== (.+)$/.exec(line);
    if (head) {
      name = head[1];
      if (name in cases) throw new Error(`two scripts are called ${name}`);
      cases[name] = "<?php ";
    } else if (name) cases[name] += `${line}\n`;
  }
  return cases;
}

/** What differs between two runs by nature: addresses, and nothing else. */
export const same = (a, b) => a === b;
