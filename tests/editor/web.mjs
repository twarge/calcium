import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { adjust, splice } from "../../web/engine.js";
for (const row of readFileSync("tests/editor/selection.tsv", "utf8").trim().split("\n").slice(1)) {
  const [from, to, len, start, end, a, b] = row.split(" ").map(Number);
  assert.deepEqual([start, end].map(p => adjust(p, from, to, len, start !== end)), [a, b]);
}
assert.deepEqual(splice("🧮\n2+2 => 4; 3+3 ⇒ 6", [
  {line: 1, start: 6, end: 8, text: "444"},
  {line: 1, start: 15, end: 17, text: "66"}
], 3, 20), ["🧮\n2+2 => 444; 3+3 ⇒ 66", 3, 23]);
