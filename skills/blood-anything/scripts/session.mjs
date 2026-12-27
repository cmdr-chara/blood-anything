import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const contract = JSON.parse(readFileSync(new URL("report.json", import.meta.url), "utf8"));

function encode(value) {
  if (typeof value !== "bigint" && !Number.isSafeInteger(value)) {
    throw new TypeError("Expected a safe integer or bigint");
  }
  const integer = BigInt(value);
  if (BigInt.asIntN(64, integer) !== integer) throw new RangeError("Expected i64");
  return String(integer);
}

function decode(line) {
  if (contract.return === "bool") {
    if (line === "true") return true;
    if (line === "false") return false;
  } else if (/^-?[0-9]+$/.test(line)) {
    const integer = BigInt(line);
    return Number.isSafeInteger(Number(integer)) ? Number(integer) : integer;
  }
  throw new Error("Invalid worker response");
}

export function openSession() {
  const binary = process.platform === "win32" ? "run.exe" : "run";
  const child = spawn(fileURLToPath(new URL(binary, import.meta.url)), ["--serve"], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const requests = [];
  let closing = false;
  let failure;
  function fail(error) {
    failure ??= error;
    for (const request of requests.splice(0)) request.reject(failure);
    if (!child.killed) child.kill();
  }
  child.on("error", fail);
  child.stdin.on("error", fail);
  child.stdout.on("error", fail);
  const finished = new Promise((resolve) => {
    child.once("close", (code) => {
      if (!closing || code !== 0 || requests.length) {
        fail(new Error("Worker exited before completing the session"));
      }
      resolve();
    });
  });
  createInterface({ input: child.stdout }).on("line", (line) => {
    if (!requests.length) return fail(new Error("Unexpected worker response"));
    try {
      const result = decode(line);
      requests.shift().resolve(result);
    } catch (error) {
      fail(error);
    }
  });

  async function call(...args) {
    if (failure) throw failure;
    if (closing) throw new Error("Session closed");
    if (args.length !== contract.arity) throw new RangeError("Wrong argument count");
    const line = args.map(encode).join(" ") + "\n";
    return new Promise((resolve, reject) => {
      requests.push({ resolve, reject });
      child.stdin.write(line);
    });
  }

  async function close() {
    if (!closing) {
      closing = true;
      child.stdin.end();
    }
    await finished;
    if (failure) throw failure;
  }

  return {
    call,
    close,
    batch: async (rows) => Promise.all(rows.map((row) => call(...row))),
  };
}
