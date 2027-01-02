"""Recreate the three little WebAssembly modules used in the Pages demo."""
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ASSETS = ROOT / "docs" / "assets"
CLI = ROOT / "skills/blood-anything/scripts/ba.py"


def run(*args, cwd=HERE):
    subprocess.run(args, cwd=cwd, check=True)


def build(work):
    target = work / "baport"
    run(sys.executable, CLI, "translate", HERE / "flatline.rs", target,
        "--rustc", "--edition", "2024")
    port = target / "port.blood"
    body = port.read_text(encoding="utf-8")
    if body.count("pub fn flatline(") != 1 or body.count("0 => true") != 1:
        sys.exit("Unexpected translator output. Review the example and its code panels.")

    # Only the export annotation and package metadata are needed for the browser.
    package = target / "package.blood"
    spec = package.read_text(encoding="utf-8").rstrip()
    if not spec.endswith("}"):
        sys.exit("Expected a Blood package")
    package.write_text(spec[:-1] + '    ffi: Ffi { symbols: ["flatline"] }\n}\n', encoding="utf-8")
    exported = body.replace("pub fn flatline", '@export("flatline")\npub fn flatline')
    for name, source in [("blood", exported), ("changed", exported.replace("0 => true", "1 => true"))]:
        port.write_text(source, encoding="utf-8")
        run("blood", "build", "baport", "--target", "wasm32-unknown-unknown",
            "--release", "--emit", "cdylib", "-o", name + ".wasm", cwd=target)

    run("rustc", "--edition=2024", "--target", "wasm32-unknown-unknown",
        "--crate-type", "cdylib", "-C", "opt-level=z", "-C", "panic=abort",
        "-C", "strip=symbols", "bridge.rs", "-o", target / "rust.wasm")
    run("node", HERE / "check.cjs", target)
    for name in ("rust.wasm", "blood.wasm", "changed.wasm"):
        (ASSETS / name).write_bytes((target / name).read_bytes())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        build(Path(tmp))
