import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import { RULES, Refusal, checkQuery, templateVariables } from "../policy.js";

const VECTORS = JSON.parse(readFileSync(new URL("policy_vectors.json", import.meta.url), "utf8"));

test("the Worker gives the answers of the vectors, as the program does", () => {
  assert.ok(VECTORS.length > 200);
  for (const { query, service, reason, parameter } of VECTORS) {
    if (service) assert.equal(checkQuery(query), service, query);
    else {
      assert.throws(() => checkQuery(query), (e) => {
        assert.ok(e instanceof Refusal, `${query}: ${e}`);
        assert.deepEqual([e.reason, e.parameter], [reason, parameter], query);
        return true;
      });
    }
  }
});

test("every variable of the templates has a rule, and every rule a variable", () => {
  assert.deepEqual(templateVariables(), [...RULES.keys()].sort());
});
