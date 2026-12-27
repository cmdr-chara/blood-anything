#!/usr/bin/env python3
"""Blood Anything • local, explicit, byte-for-byte migration checks."""

import argparse
import base64
import collections
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

SKIP = {
    ".git",
    ".blood",
    ".blood-anything",
    "node_modules",
    "target",
    ".venv",
    "build",
    "dist",
    "vendor",
    "__pycache__",
    ".gradle",
}
EXT = set(
    "rs blood kt kts java swift c h cpp cc zig go py js mjs ts mts tsx jsx cs rb php m mm dart lua sh bash".split()
)


BLOOD_VERSION = "0.0.23"


def package_manifest(name, fields=""):
    return f'''Package {{
    name: "{name}"
    version: "0.1.0"
    toolchain: "{BLOOD_VERSION}"
{fields}}}
'''


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def read(path):
    def unique(pairs):
        require(len(dict(pairs)) == len(pairs), f"duplicate key in {path}")
        return dict(pairs)

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("w", dir=path.parent, delete=False, encoding="utf-8") as tmp:
        json.dump(data, tmp, indent=2, ensure_ascii=False)
        tmp.write("\n")
    os.replace(tmp.name, path)


def scan(root):
    require(root.is_dir(), "expected a project directory")
    groups = collections.Counter()
    for folder, dirs, files in os.walk(root, onerror=lambda e: sys.exit(str(e))):
        dirs[:] = [d for d in dirs if d not in SKIP and not d.startswith(".")]
        for name in files:
            path = Path(folder) / name
            ext = path.suffix[1:]
            if ext in EXT and not path.is_symlink():
                groups[ext] += 1
    print(json.dumps(dict(sorted(groups.items())), indent=2))


def init(root):
    require(root.is_dir(), "expected a project directory")
    state = root / ".blood-anything"
    state.mkdir(exist_ok=False)
    write(
        state / "plan.json",
        {
            "units": {
                "example": {
                    "original": ["./original"],
                    "blood": ["./candidate"],
                    "cases": [
                        {"id": "empty", "stdin": ""},
                        {"id": "sample", "stdin": "42\n"},
                    ],
                }
            }
        },
    )
    (state / "HANDOFF.md").write_text(
        "# Migration\n\n## Scope and exclusions\n\n## Build commands and revisions\n\n"
        "## Verified behavior and unresolved differences\n\n## Next unit and rollback\n",
        encoding="utf-8",
    )
    (state / ".gitignore").write_text(
        "*.record.json\n*.bench.json\n*.profile.json\n*.route.json\n*.hotspots.json\n*.holdout.json\n*.failure.json\n",
        encoding="utf-8",
    )
    print(state / "plan.json")


def validate(name, unit):
    require(
        isinstance(name, str)
        and name.isascii()
        and name.replace("-", "").replace("_", "").isalnum(),
        "use an ASCII unit name containing letters, digits, - or _",
    )
    require(
        isinstance(unit, dict) and set(unit) == {"original", "blood", "cases"},
        f"{name}: invalid unit",
    )
    for key in ("original", "blood"):
        args = unit[key]
        require(
            isinstance(args, list) and args and all(isinstance(a, str) for a in args) and args[0],
            f"{name}: {key} must be an argv array",
        )
    require(unit["original"] != unit["blood"], "identical command lines")
    cases = unit["cases"]
    require(isinstance(cases, list) and cases, "empty case list")
    ids = set()
    for c in cases:
        require(
            isinstance(c, dict)
            and set(c) == {"id", "stdin"}
            and isinstance(c["id"], str)
            and c["id"].strip()
            and c["id"] not in ids
            and isinstance(c["stdin"], str),
            f"{name}: invalid or duplicate case",
        )
        ids.add(c["id"])


def execute(root, argv, case, timeout):
    start = time.perf_counter_ns()
    run = subprocess.run(
        argv,
        cwd=root,
        input=case["stdin"].encode(),
        capture_output=True,
        timeout=timeout,
        shell=False,
    )
    elapsed = time.perf_counter_ns() - start
    require(run.returncode >= 0, f"{case['id']}: terminated by signal {-run.returncode}")
    return {
        "exit": run.returncode,
        "stdout": base64.b64encode(run.stdout).decode(),
        "stderr": base64.b64encode(run.stderr).decode(),
    }, elapsed


def verify(actual, expected, label):
    fields = [k for k in ("exit", "stdout", "stderr") if actual[k] != expected[k]]
    require(not fields, f"{label}: different {', '.join(fields)}")


def compare(args, name, unit, root, state):
    record = state / (name + ".record.json")
    spec = {"original": unit["original"], "cases": unit["cases"]}
    key = digest(json.dumps(spec, sort_keys=True).encode())
    cases = unit["cases"]
    if args.action == "record":
        require(
            not record.exists() or args.replace,
            "baseline exists; review changes before --replace",
        )
        results = {}
        for case in cases:
            first, _ = execute(root, unit["original"], case, args.timeout)
            again, _ = execute(root, unit["original"], case, args.timeout)
            verify(again, first, f"{name}/{case['id']} unstable original")
            results[case["id"]] = first
        require(any(x["exit"] == 0 for x in results.values()), "no successful baseline case")
        write(record, {"version": 1, "spec": key, "results": results})
        print(f"RECORDED {name}: {len(cases)} cases")
        return
    baseline = read(record)
    require(
        baseline["version"] == 1
        and baseline["spec"] == key
        and set(baseline["results"]) == {c["id"] for c in cases},
        f"{name}: stale baseline",
    )
    if args.action == "contract":
        for result in baseline["results"].values():
            require(
                type(result["exit"]) is int and 0 <= result["exit"] <= 255,
                "invalid exit code",
            )
            for field in ("stdout", "stderr"):
                base64.b64decode(result[field], validate=True)
        print(f"PASS {name} contract")
        return
    order = ("original",) if args.action == "drift" else ("original", "blood")
    for case in cases:
        for side in order:
            result, _ = execute(root, unit[side], case, args.timeout)
            verify(result, baseline["results"][case["id"]], f"{name}/{case['id']} {side}")
    print(f"PASS {name}: {len(cases)} cases, {'+'.join(order)}")
    if args.action != "bench":
        return
    report = {
        "unit": name,
        "plan_sha256": digest(json.dumps(unit, sort_keys=True).encode()),
        "metric": "wall_ns_including_process_startup",
        "warmup_pairs": 2,
        "cases": {},
    }
    for case in cases:
        raw = {s: [] for s in order}
        for i in range(args.runs + 2):
            for side in order[:: 1 if i % 2 == 0 else -1]:
                result, ns = execute(root, unit[side], case, args.timeout)
                verify(
                    result,
                    baseline["results"][case["id"]],
                    f"{name}/{case['id']} {side}",
                )
                if i >= 2:
                    raw[side].append(ns)
        times = {
            s: {
                "median_ns": statistics.median(v),
                "p95_ns": sorted(v)[math.ceil(0.95 * len(v)) - 1],
                "samples_ns": v,
            }
            for s, v in raw.items()
        }
        report["cases"][case["id"]] = times
        ratios = [x / y for x, y in zip(raw["original"], raw["blood"], strict=True)]
        times["paired_speedup"] = {"samples": ratios, "median": statistics.median(ratios)}
        print(case["id"], *(f"{s}={times[s]['median_ns'] / 1e6:.3f}ms" for s in order))
    write(state / (name + ".bench.json"), report)


def main():
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    if sys.argv[1:2] == ["body-coverage"]:
        from body_coverage import main as body_coverage

        return body_coverage(sys.argv[2:])
    if sys.argv[1:2] == ["build"]:
        from targets import build

        return build(sys.argv[2:])
    if sys.argv[1:2] in (["verify"], ["mutate"], ["calibrate"], ["infer"], ["approve"], ["freeze"]):
        from verification import main as verify_port

        return verify_port(sys.argv[1:])
    if sys.argv[1:2] in (["activate"], ["restore"]):
        from caller_link import main as link

        return link(sys.argv[1:])
    if sys.argv[1:2] == ["function"]:
        from function_protocol import main as function

        return function(sys.argv[2:])
    if sys.argv[1:3] == ["app", "convert"] or sys.argv[1:2] in (["plan"], ["convert"], ["export"]):
        from conversion import main as convert

        return convert(sys.argv[1:])
    if sys.argv[1:2] == ["workspace"]:
        from workspace import workspace

        p = argparse.ArgumentParser(
            description="Plan Rust modules. Add --output to compile and verify trusted code."
        )
        p.add_argument("root", type=Path)
        p.add_argument("--output", type=Path)
        p.add_argument("--jobs", type=int, default=1)
        p.add_argument("--count", type=int, default=32)
        p.add_argument("--edges", action="store_true")
        p.add_argument("--bench", action="store_true")
        return workspace(p.parse_args(sys.argv[2:]))
    if sys.argv[1:2] in (
        ["lab"],
        ["app"],
        ["bridge"],
        ["mcp"],
        ["translate"],
        ["live-http"],
        ["migrate"],
    ):
        import runpy

        name = {
            "bridge": "bridge.py",
            "lab": "lab.py",
            "app":"application.py",
            "mcp": "server.py",
            "translate": "translate.py",
            "migrate": "migrate.py",
            "live-http": "live_http.py",
        }[sys.argv.pop(1)]
        runpy.run_path(str(Path(__file__).with_name(name)), run_name="__main__")
        return
    import workflow

    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Conversion: app convert, plan, convert, export, function, build, activate, restore. Verification: verify, mutate, calibrate, infer, approve, freeze, body-coverage. See also app (React), lab, workspace, migrate, translate, live-http, bridge (FFI), mcp (stdio). Use COMMAND --help.",
    )
    parser.add_argument(
        "action",
        choices=["scan", "init", "record", "diff", "bench", "gate"]
        + workflow.DISCOVERY
        + workflow.ACTIONS,
    )
    parser.add_argument("root", type=Path, nargs="?", default=Path.cwd())
    parser.add_argument("--depth", type=int, default=2)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--count", type=int, default=50)
    parser.add_argument("--property", choices=["idempotent", "success", "deterministic"])
    parser.add_argument("--trace", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--share", type=float)
    parser.add_argument("--speedup", type=float)
    parser.add_argument("--unit")
    parser.add_argument("--timeout", type=float, default=10)
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--replace", action="store_true")
    args = parser.parse_args()
    require(not args.property or args.action == "fuzz", "--property requires fuzz")
    root = args.root.resolve()
    require(
        math.isfinite(args.timeout) and args.timeout > 0 and args.runs >= 2,
        "invalid timeout or runs",
    )
    require(not args.replace or args.action == "record", "--replace only applies to record")
    state = root / ".blood-anything"
    require(not state.is_symlink(), "refusing a linked state directory")
    if args.action in ("scan", "init"):
        return (scan if args.action == "scan" else init)(root)
    require(1 <= args.count <= 10000, "invalid sample count")
    if args.action in workflow.DISCOVERY:
        return workflow.discover(args, root)
    require(
        not any(p.is_symlink() for p in state.glob("*.json")),
        "linked state files refused",
    )
    plan = read(state / "plan.json")
    require(
        isinstance(plan, dict)
        and set(plan) == {"units"}
        and isinstance(plan["units"], dict)
        and plan["units"],
        "expected a nonempty units object",
    )
    units = plan["units"]
    for name, unit in units.items():
        validate(name, unit)
    if args.action in ("gate", "go"):
        require(args.unit is None, "gate always checks the entire plan")
    elif args.unit is not None:
        units = {args.unit: units[args.unit]}
    workflow.run(args, root, state, units)


if __name__ == "__main__":
    try:
        main()
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        AttributeError,
        ArithmeticError,
        subprocess.SubprocessError,
    ) as error:
        sys.exit(f"FAIL: {error}")
