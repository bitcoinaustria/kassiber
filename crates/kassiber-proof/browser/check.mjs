// node check.mjs FOLDER [PDF...] tests the module `build.sh` wrote.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";

const [folder, ...documents] = process.argv.slice(2);
const { run } = await import(pathToFileURL(resolve(folder, "kassiber-proof.js")));
const module = await WebAssembly.compile(await readFile(resolve(folder, "kassiber-proof.wasm")));
const file = name => readFile(new URL(name, import.meta.url));
const call = (command, ...input) => run(module, command, input);

const proof = new Uint8Array(await file("../tests/data/funds-2026-12-25.proof"));
const claims = JSON.parse(call(["verify"], proof));
assert.equal(claims.claim.kind, "funds");
assert.equal(claims.file, false);
// Input may arrive in pieces, and one changed byte breaks the proof.
assert.equal(call(["verify"], proof.subarray(0, 9000), proof.subarray(9000)), JSON.stringify(claims) + "\n");
const changed = proof.slice();
changed[changed.length - 40000] ^= 4;
assert.throws(() => call(["verify"], changed), /the proof is not valid/);
const newer = proof.slice();
newer[15] = "3".charCodeAt(0);
assert.throws(() => call(["verify"], newer), /newer than this checker/);
assert.throws(() => call(["verify"], proof.subarray(0, 5000)), /invalid Kassiber Proof/);

// The compressed program must occupy its entire field, even when the
// surrounding lengths and the remaining proof are otherwise correct.
const statement = proof.indexOf(10) + 1;
const program = statement + 4 + new DataView(proof.buffer).getUint32(statement, true);
const size = new DataView(proof.buffer).getUint32(program, true);
const end = program + 4 + size;
const padded = new Uint8Array(proof.length + 1);
padded.set(proof.subarray(0, end));
padded.set(proof.subarray(end), end + 1);
new DataView(padded.buffer).setUint32(program, size + 1, true);
assert.throws(() => call(["verify"], padded), /invalid Kassiber Proof/);

for (const path of documents) {
  const pdf = new Uint8Array(await readFile(path));
  const shown = JSON.parse(call(["verify"], pdf));
  const code = shown.code ?? shown.claim.code;
  const size = value => new Uint8Array(new BigUint64Array([BigInt(value)]).buffer);
  const frame = bytes => [new Uint8Array(4), size(bytes.length), bytes];
  assert.equal(JSON.parse(call(["labels", code])).folder, false);
  if (shown.code) assert.equal(call(["compare", code], ...frame(pdf)), "match\n");
  const other = pdf.slice();
  other[2000] ^= 1;
  assert.throws(() => call(["verify"], other), /the file was changed/);
  if (shown.code) assert.throws(() => call(["compare", code], ...frame(other)), /does not match/);
  console.log(path, JSON.stringify(shown.result ?? shown));
}
console.log("The browser checker works.");
