// Run a trusted Preview 1 command with the process standard streams.
import { readFile } from "node:fs/promises";
import { WASI } from "node:wasi";

const args = process.argv.slice(2);
const wasi = new WASI({ version: "preview1", args, returnOnExit: true });
const { instance } = await WebAssembly.instantiate(
    await readFile(args[0]),
    wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
