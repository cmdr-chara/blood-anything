"""Build and compare standalone Blood commands and scalar workers."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from ba import execute, package_manifest, read, require, verify, write

EXECUTABLE = "run.exe" if os.name == "nt" else "run"


def build(root, source):
    manifest = package_manifest("converted", '    entry: "converted.main"\n')
    (root / "package.blood").write_text(manifest)
    (root / "main.blood").write_text(
        "namespace converted\n\n" + source, encoding="utf-8"
    )
    for command in (["check", "--all-errors"], ["build", "-o", EXECUTABLE]):
        result = subprocess.run(
            ["blood", *command, "--db", root.parent / (command[0] + "-db")],
            cwd=root,
            text=True,
            capture_output=True,
            timeout=120,
        )
        require(result.returncode == 0, result.stdout + result.stderr)
    return root / EXECUTABLE


def application(args, root):
    from cli_source import Program

    entry = args.source.resolve()
    source = Program(entry).translate()
    binary = build(root, source)
    if not args.cases:
        return {"status": "BUILT"}
    manifest = read(args.cases)
    require(manifest.get("kind", "cli") == "cli", "expected a CLI manifest")
    require(set(manifest) <= {"kind", "cases"}, "the entry determines the command")
    cases = manifest["cases"]
    require(isinstance(cases, list) and cases, "expected CLI cases")
    runtime = sys.executable if entry.suffix == ".py" else "node"
    for index, case in enumerate(cases):
        require(
            isinstance(case, dict) and set(case) <= {"id", "args", "stdin"},
            "expected a case with args and stdin",
        )
        require(isinstance(case.get("stdin", ""), str), "stdin must be text")
        inputs = case.get("args", [])
        require(
            isinstance(inputs, list) and all(isinstance(x, str) for x in inputs),
            "args must be a string list",
        )
        data = {"stdin": case.get("stdin", ""), "id": str(index)}
        expected, _ = execute(entry.parent, [runtime, entry, *inputs], data, 10)
        actual, _ = execute(entry.parent, [binary, *inputs], data, 10)
        verify(actual, expected, f"case {index}")
    return {"status": "PASS", "matched": len(cases)}


def dispatch(args):
    if args.action == "plan":
        from scalar_worker import plan

        return plan(args)
    dest = args.destination.absolute()
    require(not os.path.lexists(dest), "destination already exists")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as stage:
        root = Path(stage) / "project"
        root.mkdir()
        if args.action == "app":
            report = application(args, root)
        else:
            from scalar_worker import convert, export

            report = (
                convert(args, root) if args.action == "convert" else export(args, root)
            )
        write(root / "report.json", report)
        root.rename(dest)
    return report


def main(argv):
    action = argv[0]
    app = action == "app"
    command = "app convert" if app else action
    parser = argparse.ArgumentParser(prog=f"ba.py {command}")
    parser.add_argument("source", type=Path)
    if action == "plan":
        parser.add_argument("--function")
    if action == "convert":
        parser.add_argument("function")
        parser.add_argument("--port", type=Path)
    if action in ("plan", "convert"):
        parser.add_argument(
            "--types", help="signature, e.g. i64,i64->bool or str,i64->str (Ruby/Go)"
        )
    if action != "plan":
        parser.add_argument("destination", type=Path)
    if app or action == "convert":
        parser.add_argument("--cases", type=Path, required=not app)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv[2:] if app else argv[1:])
    args.action = action
    try:
        result = dispatch(args)
    except (
        ValueError,
        OSError,
        KeyError,
        TypeError,
        AttributeError,
        subprocess.SubprocessError,
    ) as error:
        if not args.json:
            raise
        print(json.dumps({"status": "ERROR", "error": str(error)}))
        sys.exit(1)
    print(json.dumps(result, indent=None if args.json else 2))
