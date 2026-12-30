"""Migration planning, evidence, replay, rollout and rollback."""

import argparse
import scenarios
import syntax_tree
from challenge import gate_trials
import ast
import datetime
import json
import math
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile

from ba import SKIP, EXT, digest, execute, compare, read, require, write

DISCOVERY = "app-inspect projects analyze doctor worth-it selftest".split()
ACTIONS = "hotspots app-replay explore profile map obligations cases report drift contract fuzz shadow replay go enable disable route log handoff".split()
MANIFESTS = set(
    "package.blood Cargo.toml pyproject.toml package.json go.mod pom.xml build.gradle build.gradle.kts Package.swift CMakeLists.txt Gemfile composer.json".split()
)
RISKS = {
    "async": r"\b(async|await|goroutine|thread|spawn|Mutex|suspend)\b",
    "native": r"\b(unsafe|extern|ctypes|JNIEnv|ffi)\b",
    "io": r"\b(socket|fetch|open|File|requests|http|fs|sql|database)\b",
    "state": r"\b(global|static|singleton|nonlocal)\b",
    "time/random": r"\b(now|time|rand|random|uuid)\b",
}


def emit(data):
    print(json.dumps(data, indent=2))


def inventory(root, projects):
    rows = []
    for folder, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d not in SKIP)
        folder = Path(folder)
        files = [
            folder / n
            for n in sorted(names)
            if not (folder / n).is_symlink() and (folder / n).is_file()
        ]
        if projects:
            found = [p.name for p in files if p.name in MANIFESTS or p.suffix == ".csproj"]
            if found:
                rows.append(dict(path=str(folder.relative_to(root)), manifests=found))
            continue
        for path in files:
            if path.suffix[1:] not in EXT:
                continue
            row = dict(path=str(path.relative_to(root)))
            rows.append(row)
            if path.stat().st_size > 1024**2:
                row.update(skip="over 1 MiB")
                continue
            text = path.read_text(errors="replace", encoding="utf-8")
            risks = [k for k, pattern in RISKS.items() if re.search(pattern, text)]
            symbols = re.findall(
                r"(?m)^\s*(?:(?:pub|export|async|public|private|static)\s+)*(?:fn|func|function|fun|def|class|struct|interface)\s+(\w+)",
                text,
            )
            if path.suffix == ".py":
                try:
                    tree = ast.parse(text)
                    symbols = [
                        s.name
                        for s in tree.body
                        if isinstance(s, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
                    ]
                    row["imports"] = sorted(
                        {
                            n.module
                            for n in ast.walk(tree)
                            if isinstance(n, ast.ImportFrom) and n.module
                        }
                        | {
                            a.name
                            for n in ast.walk(tree)
                            if isinstance(n, ast.Import)
                            for a in n.names
                        }
                    )[:30]
                except (SyntaxError, RecursionError):
                    risks.append("parse error")
            row.update(syntax_tree.analyze(path.suffix, text))
            if row.get("syntax_error"):
                risks.append("incomplete syntax tree")
                symbols = []
            elif row.get("functions"):
                symbols = list(dict.fromkeys([f["name"] for f in row["functions"]] + symbols))
            row.update(
                lines=len(text.splitlines()),
                symbols=symbols[:30],
                risks=risks,
                candidate=bool(
                    symbols
                    and path.suffix != ".blood"
                    and not re.search(r"(^|[/_.-])(tests?|spec)([/_.-]|$)", row["path"])
                ),
            )
    if not projects:
        rows.sort(
            key=lambda r: (
                not r.get("candidate"),
                len(r.get("risks", [])),
                r.get("lines", 0),
                r["path"],
            )
        )
    emit({"count": len(rows), "items": rows[:100], "truncated": len(rows) > 100})


def discover(a, root):
    require(root.is_dir(), "expected directory")
    if a.action == "app-inspect":
        return scenarios.inspect(a.trace)
    if a.action == "doctor":
        return emit(
            {
                tool: bool(shutil.which(tool))
                for tool in (
                    "blood",
                    "cc",
                    "rustc",
                    "go",
                    "node",
                    "python3",
                    "codex",
                    "opencode",
                    "claude",
                    "adb",
                    "xcrun",
                )
            }
        )
    if a.action == "worth-it":
        require(
            a.share is not None
            and 0 <= a.share <= 1
            and a.speedup
            and math.isfinite(a.speedup)
            and a.speedup > 0,
            "supply --share 0..1 and --speedup >0",
        )
        return emit(
            dict(
                estimated_speedup=1 / (1 - a.share + a.share / a.speedup),
                ignores_boundary_cost=True,
            )
        )
    if a.action == "selftest":
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / ".blood-anything"
            unit = dict(
                original=[sys.executable, "-c", "print(42)"],
                blood=[sys.executable, "-c", "print(40+2)"],
                cases=[dict(id="probe", stdin="")],
            )
            compare(
                argparse.Namespace(action="record", replace=False, timeout=5),
                "probe",
                unit,
                Path(tmp),
                state,
            )
            opts = argparse.Namespace(action="gate", timeout=5)
            compare(opts, "probe", unit, Path(tmp), state)
            for field, code in zip(
                ("stdout", "stderr", "exit"),
                (
                    "print(0)",
                    "print(42);import sys;print(1,file=sys.stderr)",
                    "print(42);exit(1)",
                ),
            ):
                unit["blood"][-1] = code
                try:
                    compare(opts, "probe", unit, Path(tmp), state)
                except ValueError as exc:
                    require("different " + field in str(exc), str(exc))
                else:
                    raise ValueError(f"missed planted {field} regression")
            print("PASS detected stdout, stderr and exit regressions")
            return
    inventory(root, a.action == "projects")


def fingerprint(root, state, name, unit):
    from verification_report import verifier_id

    inputs = [state / (name + ".record.json")]
    holdout = state / (name + ".holdout.json")
    if holdout.exists():
        inputs.append(holdout)
    policy = state / "policy.json"
    if policy.exists():
        inputs.append(policy)
        for rel in read(policy).get("inputs", []):
            path = (root / rel).resolve()
            require(
                path.is_relative_to(root) and path.is_file(),
                "missing or external policy input",
            )
            inputs.append(path)
    for side in ("original", "blood"):
        for i, arg in enumerate(unit[side]):
            if not i and not os.path.dirname(arg):
                arg = shutil.which(arg) or arg
            path = root / arg
            if path.is_file():
                inputs.append(path)
            elif not i:
                raise ValueError(f"missing executable for {side}")
    hashes = [digest(p.read_bytes()) for p in inputs]
    return digest(json.dumps([verifier_id(), unit, hashes], sort_keys=True).encode())


def budget(state, name, unit, key):
    path = state / "policy.json"
    if not path.exists():
        return
    policy = read(path)
    require(
        isinstance(policy, dict)
        and set(policy) <= {"inputs", "min_cases", "max_median_ratio", "max_p95_ratio"}
        and isinstance(policy.get("inputs", []), list),
        "invalid policy",
    )
    minimum = policy.get("min_cases", 1)
    require(
        type(minimum) is int and 1 <= minimum <= len(unit["cases"]),
        "minimum case count unmet",
    )
    for metric in ("median", "p95"):
        field = f"max_{metric}_ratio"
        if field not in policy:
            continue
        limit = policy[field]
        require(
            type(limit) in (float, int) and math.isfinite(limit) and limit > 0,
            "invalid ratio",
        )
        report = read(state / (name + ".bench.json"))
        require(report.get("fingerprint") == key, "stale benchmark, rerun bench")
        for case in unit["cases"]:
            times = report["cases"][case["id"]]
            ratio = times["blood"][metric + "_ns"] / times["original"][metric + "_ns"]
            require(
                ratio <= limit,
                f"{name}/{case['id']} {metric} ratio {ratio:.3f} exceeds {limit}",
            )


def summary(a, units, state):
    rows = {}
    for name, u in units.items():
        record = state / (name + ".record.json")
        bench = state / (name + ".bench.json")
        route = state / (name + ".route.json")
        missing = []
        if not record.exists():
            missing.append("record")
        if not any(not c["stdin"] for c in u["cases"]):
            missing.append("consider empty input")
        if record.exists() and not any(x["exit"] for x in read(record)["results"].values()):
            missing.append("consider failure paths")
        rows[name] = dict(
            cases=len(u["cases"]),
            recorded=record.exists(),
            benchmark=bench.exists(),
            selected=read(route)["side"] if route.exists() else "original",
            review=missing,
        )
        if a.action == "cases":
            rows[name] = [{"id": c["id"], "bytes": len(c["stdin"].encode())} for c in u["cases"]]
        elif a.action == "obligations":
            rows[name] = missing
        elif a.action == "log":
            rows[name] = read(route)["history"] if route.exists() else []
    if a.action != "report":
        return emit(rows)
    print("# Migration report\n\nLocal artifacts only. Run gate to revalidate.\n")
    print(
        "| Unit | Cases | Recording | Benchmark | Selected | Review |\n|---|---:|---|---|---|---|"
    )
    for name, r in rows.items():
        print(
            f"| {name} | {r['cases']} | {r['recorded']} | {r['benchmark']} | {r['selected']} | {', '.join(r['review'])} |"
        )
    for name, r in rows.items():
        if r["benchmark"]:
            print(f"\n## {name} · saved timings including startup\n")
            for i, pair in enumerate(read(state / (name + ".bench.json"))["cases"].values(), 1):
                print(
                    f"- Case {i} · median speedup {pair['original']['median_ns'] / pair['blood']['median_ns']:.3f}×"
                )


def challenges(a, root, state, name, u):
    failure = state / (name + ".failure.json")
    rng = random.Random(a.seed)
    if a.action == "shadow":
        require(
            a.trace and a.trace.is_file(),
            "supply --trace PATH to JSONL with stdin strings",
        )
        samples = [
            json.loads(line)["stdin"] for line in a.trace.read_text().splitlines() if line.strip()
        ]
    elif a.action == "replay":
        samples = [read(failure)["stdin"]]
    else:
        samples = []
        for i in range(a.count):
            s = rng.choice(u["cases"])["stdin"]
            j = rng.randrange(len(s) + 1)
            token = rng.choice(
                [
                    "\0",
                    "\n",
                    "é",
                    "🔥",
                    "-1",
                    "9" * 20,
                    " ",
                    "\r\n",
                    chr(rng.randrange(32, 127)),
                ]
            )
            samples.append(rng.choice([s[:j] + token + s[j:], s[:j], s * 2, token]))
    require(
        samples and all(isinstance(s, str) for s in samples),
        "expected nonempty text corpus",
    )

    prop = read(failure).get("property") if a.action == "replay" else getattr(a, "property", None)

    applicable = 0

    def differs(s):
        nonlocal applicable
        case = dict(id="challenge", stdin=s)
        x, y = [execute(root, u[side], case, a.timeout)[0] for side in ("original", "blood")]
        fields = [k for k in x if x[k] != y[k]]
        if fields:
            return fields
        if prop == "success" and x["exit"] != 0:
            return ["nonzero-exit"]
        if prop == "deterministic":
            return [
                side + " unstable"
                for side in ("original", "blood")
                if execute(root, u[side], case, a.timeout)[0] != x
            ]
        if prop == "idempotent" and x["exit"] == 0:
            applicable += 1
            import base64

            again = dict(id="idempotent", stdin=base64.b64decode(x["stdout"]).decode("utf-8"))
            return [
                side + " not idempotent"
                for side in ("original", "blood")
                if execute(root, u[side], again, a.timeout)[0] != x
            ]
        return []

    for index, s in enumerate(samples):
        fields = differs(s)
        if fields:
            if a.action == "fuzz":
                width = max(1, len(s) // 2)
                attempts = 0
                while width and attempts < 50:
                    for j in range(0, len(s), width):
                        attempts += 1
                        smaller = s[:j] + s[j + width :]
                        if differs(smaller) == fields:
                            s = smaller
                            break
                        if attempts >= 50:
                            break
                    else:
                        width //= 2
                write(
                    failure,
                    dict(seed=a.seed, index=index, stdin=s, fields=fields, property=prop),
                )
            raise ValueError(f"{name} sample {index} differs in {fields}")
    require(prop != "idempotent" or applicable, "no successful inputs for idempotence")
    print(f"PASS {name} {len(samples)} {a.action} samples")


def run(a, root, state, units):
    if a.action in ("map", "cases", "obligations", "report", "log"):
        return summary(a, units, state)
    if a.action in (
        "enable",
        "disable",
        "route",
        "handoff",
        "shadow",
        "replay",
        "app-replay",
        "explore",
    ):
        require(a.unit is not None, "select --unit NAME")
    for name, u in units.items():
        route = state / (name + ".route.json")
        record = state / (name + ".record.json")
        action = a.action

        def check(mode):
            compare(argparse.Namespace(**{**vars(a), "action": mode}), name, u, root, state)
            if mode == "gate":
                return gate_trials(root, state, name, u, a.timeout)

        if action == "app-replay":
            scenarios.check(a, root, name, u)
            continue
        if action == "explore":
            count = 0
            for sample in scenarios.sequences(a, u):
                case = dict(id=str(count), stdin=sample)
                x, y = [
                    execute(root, u[side], case, a.timeout)[0] for side in ("original", "blood")
                ]
                require(x == y and x["exit"] == 0, f"{name} sequence {count} failed")
                count += 1
            print(f"PASS {name} {count} sequences")
            continue
        if action in ("fuzz", "shadow", "replay"):
            challenges(a, root, state, name, u)
            continue
        if action in ("route", "disable", "enable"):
            cfg = read(route) if route.exists() else dict(side="original", history=[])
            if action == "route":
                side = cfg["side"]
                if side == "blood":
                    try:
                        key = fingerprint(root, state, name, u)
                        require(key == cfg["fingerprint"], "changed build or recording")
                        budget(state, name, u, key)
                    except (ValueError, OSError, KeyError, TypeError):
                        print("Stale selection, falling back to original", file=sys.stderr)
                        side = "original"
                sys.exit(subprocess.run(u[side], cwd=root, timeout=a.timeout).returncode)
            if action == "enable":
                key = fingerprint(root, state, name, u)
                check("gate")
                require(key == fingerprint(root, state, name, u), "changed during gate")
                budget(state, name, u, key)
                cfg.update(side="blood", fingerprint=key)
            else:
                cfg.update(side="original")
            cfg["history"].append(
                dict(
                    action=action,
                    utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                )
            )
            write(route, cfg)
            print(name, cfg["side"])
            continue
        if action == "hotspots":
            from performance import hotspots

            check("drift")
            hotspots(root, state, name, u, a.timeout)
            continue
        if action == "profile":
            check("diff")
            profile(a, root, state, name, u)
            continue
        if action == "go":
            if not record.exists():
                check("record")
            run(
                argparse.Namespace(**{**vars(a), "action": "bench"}),
                root,
                state,
                {name: u},
            )
            action = "gate"
        if action == "handoff":
            require(
                a.output and not a.output.exists() and len(u["blood"]) == 1,
                "need a single executable and fresh --output directory",
            )
            evidence = check("gate")
            budget(state, name, u, fingerprint(root, state, name, u))
            with tempfile.TemporaryDirectory(dir=a.output.parent) as tmp:
                stage = Path(tmp)
                binary = shutil.copyfile(root / u["blood"][0], stage / "candidate")
                binary.chmod(0o700)
                for c in u["cases"]:
                    actual, _ = execute(stage, ["./candidate"], c, a.timeout)
                    require(
                        actual == read(record)["results"][c["id"]],
                        f"handoff failed for {c['id']}",
                    )
                for c, expected in evidence:
                    actual, _ = execute(stage, ["./candidate"], c, a.timeout)
                    require(actual == expected, f"unseen handoff failure {c['id']}")
                write(
                    stage / "receipt.json",
                    dict(
                        unit=name,
                        cases=len(u["cases"]),
                        unseen=len(evidence),
                        sha256=digest(binary.read_bytes()),
                    ),
                )
                stage.rename(a.output)
            continue
        if action == "bench":
            key = fingerprint(root, state, name, u)
        check(action)
        if action == "bench":
            require(key == fingerprint(root, state, name, u), "changed during benchmark")
            path = state / (name + ".bench.json")
            write(path, dict(read(path), fingerprint=key))
        if action == "gate" and (state / "policy.json").exists():
            budget(state, name, u, fingerprint(root, state, name, u))
    if a.action in ("gate", "go"):
        print(f"GATE PASS: {len(units)} declared units. Coverage outside these cases is unknown.")


def profile(a, root, state, name, u):
    require(sys.platform in ("linux", "darwin"), "RSS profiling requires Linux or macOS")
    results = {}
    baseline = read(state / (name + ".record.json"))["results"]
    with tempfile.TemporaryDirectory() as tmp:
        helper = str(Path(tmp) / "measure")
        subprocess.run(
            ["cc", "-O2", str(Path(__file__).with_name("measure.c")), "-o", helper],
            check=True,
        )
        for c in u["cases"]:
            pair = {}
            for side in ("original", "blood"):
                output = Path(tmp) / "usage"
                output.unlink(missing_ok=True)
                cmd = u[side].copy()
                if "/" not in cmd[0]:
                    cmd[0] = shutil.which(cmd[0]) or cmd[0]
                argv = [helper, str(output), str(math.ceil(a.timeout)), *cmd]
                actual, _ = execute(root, argv, c, a.timeout + 2)
                require(
                    actual == baseline[c["id"]] and output.is_file(),
                    "profile failed or output changed",
                )
                ns, us, rss = map(int, output.read_text().split())
                pair[side] = dict(
                    wall_ns=ns,
                    cpu_us=us,
                    peak_rss_bytes=rss * (1 if sys.platform == "darwin" else 1024) or None,
                )
            results[c["id"]] = pair
    write(state / (name + ".profile.json"), results)
    emit({name: results})
