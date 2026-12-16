// node check-file.mjs WORKFLOW [INDEX.json]
//
// Runs the page script (check.mjs) over a workflow file and prints the answer as the page shows it. INDEX.json is a copy of
// https://tools.azlin.io/v1/index.json (curl -fsS https://tools.azlin.io/v1/index.json -o index.json); without it the tools are
// not checked.

import { readFileSync } from "node:fs";
import { checkWorkflow, reportText, storeOf } from "./check.mjs";

const [file, indexFile, extra] = process.argv.slice(2);
if (!file || extra !== undefined) {
  console.error("usage: node check-file.mjs WORKFLOW [INDEX.json]");
  process.exit(2);
}
const store = indexFile ? storeOf(JSON.parse(readFileSync(indexFile, "utf8"))) : null;
process.stdout.write(reportText(checkWorkflow(readFileSync(file, "utf8"), store)));
