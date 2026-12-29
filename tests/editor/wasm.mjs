import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";
import { load, splice } from "../../web/engine.js";

// Exercise the same streaming loader and ABI as the page without a server.
globalThis.fetch = async url => new Response(await readFile(url), {
  headers: { "Content-Type": "application/wasm" }
});
const { call } = await load();
const source = "# 🧮\n    2+2 => 99; 3+3 ⇒ 7";
const syntax = JSON.parse(call("calcium_syntax", source));
assert.equal(syntax.lines[0].kind, "heading");
assert.equal(syntax.slots.length, 2);
assert.ok(syntax.tokens[1].length);
const answers = JSON.parse(call("calcium_evaluate", source));
assert.deepEqual(answers.map(a => a.text), ["4", "6"]);
assert.equal(splice(source, answers, 0, 0)[0], call("calcium_rewrite", source));
assert.equal(call("calcium_rewrite", "a\0b"), null);
