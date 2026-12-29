// Loads the WebAssembly engine and returns the string-in, string-out caller.
// Shared by the page (tokens and line kinds, the every-keystroke paint) and
// the worker (evaluation); each side instantiates its own copy of the same
// cached module, so a long evaluation never blocks the paint.
export async function load() {
  const wasm = await WebAssembly.instantiateStreaming(
    fetch(new URL("calcium_ffi.wasm", import.meta.url)));
  const engine = wasm.instance.exports;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();

  /** Calls a `char* -> char*` export, owning both buffers correctly. */
  function call(name, text) {
    if (text.includes("\0")) return null;
    const bytes = encoder.encode(text);
    const inPtr = engine.calcium_alloc(bytes.length + 1);
    new Uint8Array(engine.memory.buffer, inPtr, bytes.length).set(bytes);
    new Uint8Array(engine.memory.buffer)[inPtr + bytes.length] = 0;
    const outPtr = engine[name](inPtr);
    engine.calcium_dealloc(inPtr, bytes.length + 1);
    if (!outPtr) return null;
    // Re-acquire the buffer: it may have moved if memory grew during the call.
    const memory = new Uint8Array(engine.memory.buffer);
    let end = outPtr;
    while (memory[end] !== 0) end++;
    const result = decoder.decode(memory.subarray(outPtr, end));
    engine.calcium_string_free(outPtr);
    return result;
  }

  return { call };
}

// All offsets are UTF-16. A selection covering an answer grows with it.
export function adjust(caret, editStart, editEnd, newLength, selected) {
  if (caret <= editStart) return caret;
  if (caret < editEnd || (!selected && caret === editEnd)) return editStart + Math.min(caret - editStart, newLength);
  return caret + newLength - (editEnd - editStart);
}

/** Writes each fresh answer into the range the engine gave for it — the
 *  text must be the text that was evaluated; returns [text, start, end]. */
export function splice(text, answers, start, end) {
  const lines = text.split("\n");
  const starts = [];
  let at = 0;
  for (const line of lines) {
    starts.push(at);
    at += line.length + 1;
  }
  const edits = [];
  for (const answer of answers) {
    const line = lines[answer.line];
    if (line === undefined) continue;
    if (answer.start > answer.end || answer.end > line.length) continue;
    const from = starts[answer.line] + answer.start;
    const to = starts[answer.line] + answer.end;
    const replacement = answer.text ? " " + answer.text : "";
    if (text.slice(from, to) !== replacement) edits.push([from, to, replacement]);
  }
  edits.sort((a, b) => b[0] - a[0]);
  for (const [from, to, replacement] of edits) {
    text = text.slice(0, from) + replacement + text.slice(to);
    const selected = start !== end;
    start = adjust(start, from, to, replacement.length, selected);
    end = adjust(end, from, to, replacement.length, selected);
  }
  return [text, start, end];
}
