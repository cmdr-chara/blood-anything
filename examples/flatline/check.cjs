// Run with Node.js. The browser uses exactly the same three exports.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const dir = process.argv[2] || path.join(__dirname, "../../docs/assets");

function load(name) {
  const binary = fs.readFileSync(path.join(dir, name + ".wasm"));
  const module = new WebAssembly.Module(binary);
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  return new WebAssembly.Instance(module).exports.flatline;
}
const rust = load("rust");
const blood = load("blood");
const changed = load("changed");
const different = [];
for (let input = 0; input <= 255; ++input) {
  const expected = rust(input);
  assert.equal(expected, Number(input === 0));
  assert.equal(blood(input), expected, "Generated Blood at " + input);
  if (changed(input) !== expected) different.push(input);
}
assert.deepEqual(different, [0, 1]);
console.log("256/256 agree. Changing 0 to 1 breaks inputs 0 and 1.");
