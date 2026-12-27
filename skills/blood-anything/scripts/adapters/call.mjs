import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

function decode(value) {
  if (value === null || typeof value !== "object") return value;
  if (Array.isArray(value)) return value.map(decode);
  switch (value.$) {
    case "float": return Number(value.v);
    case "int": return BigInt(value.v);
    case "bytes": return Buffer.from(value.v, "base64");
    case "map": return new Map(value.v.map(([k, v]) => [decode(k), decode(v)]));
    default: return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, decode(v)]));
  }
}

function encode(value) {
  if (typeof value === "bigint") return { $: "int", v: String(value) };
  if (typeof value === "number") {
    if (Object.is(value, -0)) return { $: "float", v: "-0" };
    if (!Number.isFinite(value)) return { $: "float", v: String(value) };
    if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
      throw new RangeError("use BigInt outside the safe range");
    }
  }
  if (value === null || ["string", "boolean", "number"].includes(typeof value)) return value;
  if (value instanceof Uint8Array) return { $: "bytes", v: Buffer.from(value).toString("base64") };
  if (value instanceof Map) return { $: "map", v: Array.from(value, ([k, v]) => [encode(k), encode(v)]) };
  if (Array.isArray(value)) return Array.from(value, encode);
  if (typeof value === "object" && [null, Object.prototype].includes(Object.getPrototypeOf(value))) {
    const pairs = Object.entries(value).map(([k, v]) => [k, encode(v)]);
    if (Object.hasOwn(value, "$")) return { $: "map", v: pairs };
    return Object.fromEntries(pairs);
  }
  throw new TypeError("unrepresentable result");
}

const [source, name, output] = process.argv.slice(2);
const args = decode(JSON.parse(readFileSync(0, "utf8")).args);
const mod = await import(pathToFileURL(source).href);
const fn = mod[name] ?? (mod.default && Object.hasOwn(mod.default, name) && mod.default[name]);
if (typeof fn !== "function") throw new TypeError("expected a named function");
let result, reply;
try {
  result = await fn(...args);
} catch (error) {
  reply = { error: { type: error?.name ?? "Error", message: String(error?.message ?? error) } };
}
writeFileSync(output, JSON.stringify(reply ?? { value: encode(result) }));
