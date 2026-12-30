"""Build a trusted Blood CLI and print its plan command."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from ba import require


def build(argv):
    parser = argparse.ArgumentParser(prog="ba.py build", description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--entry", help="qualified entry, defaults to package entry")
    parser.add_argument("--target", choices=("native", "wasi", "windows-x64"), default="native")
    parser.add_argument("--emit-ir", action="store_true", help="emit LLVM IR into a fresh directory")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args(argv)
    package = args.package.resolve()
    destination = args.output.absolute()
    require((package / "package.blood").is_file(), "expected a Blood package")
    require(not os.path.lexists(destination), "output already exists")
    flags = []
    if args.entry:
        require(not args.entry.startswith("-"), "invalid build entry")
        flags.append(args.entry)
    if args.target == "windows-x64":
        flags.extend(["--target", "x86_64-pc-windows-msvc"])
    elif args.target == "wasi":
        flags.extend(["--target", "wasm32-wasip1"])
    if args.emit_ir:
        flags.extend(["--emit", "ir"])
    elif args.target == "windows-x64" or (args.target == "native" and os.name == "nt"):
        require(destination.suffix.lower() == ".exe", "use an .exe output on Windows")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp, tempfile.TemporaryDirectory() as db:
        artifact = Path(tmp) / destination.name
        result = subprocess.run(
            ["blood", "build", *flags, "-o", str(artifact)],
            env={**os.environ, "BLOOD_DB": db},
            cwd=package, capture_output=True, timeout=420,
        )
        require(result.returncode == 0, (result.stderr + result.stdout).decode(errors="replace"))
        if args.emit_ir:
            require(any(artifact.glob("*.ll")), "compiler produced no LLVM modules")
        else:
            require(artifact.is_file(), "compiler produced no executable")
        require(not os.path.lexists(destination), "output already exists")
        artifact.rename(destination)
    report = dict(target=args.target, output=str(destination))
    if not args.emit_ir:
        command = [str(destination)]
        if args.target == "wasi":
            runner = Path(__file__).resolve().with_name("wasi.mjs")
            command = ["node", "--disable-warning=ExperimentalWarning", str(runner), *command]
        report["blood"] = command
    print(json.dumps(report))
