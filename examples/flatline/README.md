# Flatline in Rust and Blood

[Try the example](https://cmdr-chara.github.io/blood-anything/#demo). The same function appears in the REDLINE trailer. The Rust `matches!` macro checks whether an unsigned byte equals zero.

The browser runs the original Rust, the generated Blood and an intentionally changed Blood translation as three small WebAssembly modules. Moving the slider calls the selected pair. The comparison also runs all 256 possible inputs. Replacing the zero pattern with one changes exactly two answers. The benchmark on ten libraries is separate.

With Node.js, run the regression check from the repository root.

```sh
node examples/flatline/check.cjs
```

## Rebuild the modules

The published modules were built on Linux x86-64 with Python 3.14, Rust nightly 2026-10-01, Blood 0.0.30, Clang 19 and wasm-ld 23. Follow the [compiler setup](../../README.md#translate-your-code), install the WebAssembly target, and make sure `clang` and `wasm-ld` are on PATH or set `BLOOD_CC` and `BLOOD_WASM_LD`. Use a fresh cache by leaving `BLOOD_DB` unset.

```sh
rustup target add wasm32-unknown-unknown --toolchain nightly-2026-10-01
RUSTUP_TOOLCHAIN=nightly-2026-10-01 python3 examples/flatline/build.py
```

The build invokes the project's Rust translator on [flatline.rs](flatline.rs). [bridge.rs](bridge.rs) exposes the Rust function to the browser. The generated Blood receives an export annotation and an FFI declaration. The script runs both the passing and deliberately failing comparisons before it writes the modules to `docs/assets`. If you change the example, update the visible code in [the page](../../docs/index.html) as well.
