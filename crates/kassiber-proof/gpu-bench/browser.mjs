// Compare two local browser builds on a synthetic report. No input,
// output or instrumented code goes into the distributed verifier.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [file, before, after] = process.argv.slice(2);
assert(file && before && after, "expected a synthetic PDF and two browser build directories");
const pdf = new Uint8Array(await readFile(file));
const changed = pdf.slice();
changed[2000] ^= 1;

async function load(path) {
  const { run } = await import(pathToFileURL(resolve(path, "kassiber-proof.js")));
  const module = await WebAssembly.compile(await readFile(resolve(path, "kassiber-proof.wasm")));
  return bytes => run(module, ["verify"], [bytes]);
}

// Each check creates one fresh instance. Wasm linear memory only grows.
// The measured size excludes the JS heap, the browser and the compiler.
function measure(verify) {
  const original = WebAssembly.Instance;
  let memory;
  WebAssembly.Instance = new Proxy(original, {
    construct(target, args) {
      const instance = new target(...args);
      assert.equal(memory, undefined);
      memory = instance.exports.memory;
      return instance;
    },
  });
  try {
    const start = performance.now();
    const result = verify(pdf);
    const elapsed = performance.now() - start;
    return { result, elapsed, bytes: memory.buffer.byteLength };
  } finally {
    WebAssembly.Instance = original;
  }
}

const control = await load(before);
const candidate = await load(after);
let reference;
for (const verify of [control, candidate, candidate, control]) {
  const { result, elapsed, bytes } = measure(verify);
  const claims = JSON.parse(result);
  assert(claims.file && claims.claim.kind === "report", "expected a PDF with a report proof");
  reference ??= result;
  assert(result === reference, "report results differ");
  const name = verify === control ? "control" : "candidate";
  console.log(name, elapsed.toFixed(1), "ms", (bytes / (1 << 20)).toFixed(2), "MiB");
}
for (const verify of [control, candidate]) {
  assert.throws(() => verify(changed), /the file was changed/);
}
console.log("Identical results. Both builds rejected the modified file.");
