"""Measure Rust comparisons and runtime reachability in a typed translation."""

import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from ba import read, require, write
from verification import REPLAY, execute, package, tokens
from verification_cases import assertions, suite_for


def blockers(records):
    """Group reported root causes, counting each affected caller once per cause."""
    blocked = {name: item for name, item in records.items() if item["todo"]}
    callers = defaultdict(set)
    roots = defaultdict(set)
    for name, item in blocked.items():
        reason = item["todo"]
        targets = set(item["calls"]) & blocked.keys()
        if reason.startswith("blocked by "):
            target = reason.removeprefix("blocked by ")
            if "." in name and "." not in target:
                target = name.split(".")[0] + "." + target
            if target in blocked:
                targets.add(target)
        if not reason.startswith("blocked by ") or not targets:
            roots[reason].add(name)
        for target in targets:
            callers[target].add(name)
    impacts = []
    for reason, direct in roots.items():
        seen = direct.copy()
        pending = list(direct)
        while pending:
            new = callers[pending.pop()] - seen
            pending.extend(new)
            seen.update(new)
        impacts.append(dict(reason=reason, direct=sorted(direct), callers=sorted(seen - direct),
                            affected=len(seen)))
    return sorted(impacts, key=lambda item: (-item["affected"], item["reason"]))


def definition(files, item):
    path = Path(item.get("file", "port.blood"))
    name = item["name"].split(".")[-1]
    pattern = rf"^(?:pub |priv )?fn {re.escape(name)}(?P<generic><|\().*? \{{$"
    for candidate in (path, Path("module.blood")):
        code = files.get(candidate, "")
        match = re.search(pattern, code, re.MULTILINE)
        if match:
            return candidate, match.end(), match["generic"] == "<"
    raise ValueError(f"missing generated function {item['name']}")


def forwarded_trap(files, active, name, detail):
    """Recognize a trap in the sole call of an exact generated forwarder.

    Some native hosts provide only addresses in the stack trace. Follow
    plain argument forwarding only, never arbitrary expressions or other
    calls. The measurement still independently probes the requested body.
    """
    seen = set()
    while name not in seen:
        seen.add(name)
        try:
            path, offset, _ = definition(files, active[name])
        except ValueError:
            return False
        match = re.match(
            r"\s*(\w+)\(\s*(?:(?:mut |move )?\w+(?:,\s*(?:mut |move )?\w+)*)?\s*\)\s*\}",
            files[path][offset:],
        )
        if not match:
            return False
        symbol = match[1]
        namespace, _, _ = name.rpartition(".")
        candidate = f"{namespace}.{symbol}" if namespace else symbol
        if candidate not in active:
            return False
        name = candidate
        if re.search(rf"blood trap: [^\n]+ in \S+\.{re.escape(symbol)}(?:#\w+)? at [^\n]+", detail):
            return True
    return False


def native(files, compiler):
    result = execute(files, compiler)
    require("error" not in result, result.get("error"))
    return result


def probe(files, compiler, baseline, item):
    path, offset, _ = definition(files, item)
    code = files[path]
    # Keep the original body reachable to Blood's type and borrow checker.
    helper = "baCoverageProbe"
    while any(helper in text for text in files.values()):
        helper += "_"
    altered = code[:offset] + f"\n    assert {helper}()" + code[offset:]
    altered += f"\npriv fn {helper}() -> bool {{ false }}\n"
    run = native({**files, path: altered}, compiler)
    require(run["tests"] == baseline["tests"], "probe changed test selection")
    symbol = item["name"].split(".")[-1]
    line = code.count("\n", 0, offset) + 2
    location = re.compile(
        rf"assertion_failed in \S+\.{re.escape(symbol)}(?:#\w+)? at "
        rf"{re.escape(path.as_posix())}:{line}\b"
    )
    reached = []
    for test, detail in run["failures"].items():
        if test in baseline["failures"] and not location.search(detail):
            continue
        require(location.search(detail), f"unexpected probe failure in {test}: {detail}")
        reached.append(test)
    return reached


def oracle_tests(binary, files, active, observations):
    """The trusted Rust oracle supplies Blood expressions and observed expectations."""
    run = subprocess.run([binary.resolve()], capture_output=True, timeout=120, check=True)
    rows = json.loads(run.stdout)
    require(isinstance(rows, list) and rows, "expected a nonempty array of Rust cases")
    tests = defaultdict(list)
    expected = defaultdict(dict)
    for index, row in enumerate(rows):
        name = row["symbol"]
        require(name in active, f"unknown or blocked symbol {name}")
        namespace, _, local = name.rpartition(".")
        namespace = namespace or "baport"
        require(re.fullmatch(r"\w+(?:\.\w+)*", namespace), "invalid observation namespace")
        label = f"ba_observation_{index}"
        kind = row["kind"]
        require(kind in ("value", "bytes", "state", "effects", "error", "panic"),
                "unknown observation kind")
        body = row["body"]
        words = [match[0] for match in tokens(body)]
        require(any(word == local and after in ("<", "(")
                    for word, after in zip(words, words[1:])), f"missing call to {name}")
        if kind == "panic":
            require("assert" not in words, "panic cases must not assert in the test")
        else:
            require("assert" in words, f"missing comparison for {name}")
        tests[namespace].append(f'test "{label}" {{\n{body}\n}}')
        qualified = f"{namespace}.{label}"
        expected[name][qualified] = kind
        observations[qualified] = row
    for namespace, cases in tests.items():
        path = Path(f"ba_observations_{namespace}.blood")
        require(path not in files, "reserved observation file")
        files[path] = "\n\n".join([f"namespace {namespace}", *cases]) + "\n"
    return expected


def referenced_declarations(files, test):
    """Propose a smaller package for simple generated modules. Replay decides."""
    declarations = defaultdict(list)
    modules = {}
    for path, code in files.items():
        if path == test or path == Path("package.blood"):
            continue
        parts = re.split(r"\n\n+(?=\S)", code)
        if not parts[0].startswith("namespace "):
            continue
        modules[path] = [parts[0]]
        for part in parts[1:]:
            match = re.match(r"(?:@[^\n]*\n)*(?:pub |priv )?(?:fn|struct|enum|trait) (\w+)", part)
            if match:
                declarations[match[1]].append((path, part))
    pending = [files[test]]
    while pending:
        for word in tokens(pending.pop()):
            for path, part in declarations.pop(word[0], []):
                modules[path].append(part)
                pending.append(part)
    reduced = {test: files[test], Path("package.blood"): files[Path("package.blood")]}
    for path, parts in modules.items():
        if len(parts) > 1:
            reduced[path] = "\n\n".join(parts) + "\n"
    return reduced


def reproduce(target, original, compiler, report, label, row, failure):
    """Keep one failed Rust comparison and remove files only after native replay."""
    namespace, _, test = label.rpartition(".")
    path = Path(f"ba_observations_{namespace}.blood")
    files = dict(original)
    files[path] = f'namespace {namespace}\n\ntest "{test}" {{\n{row["body"]}\n}}\n'

    # Removing preceding observations changes only the test's source line.
    def diagnostic(detail):
        return re.sub(rf"{re.escape(path.name)}:\d+", path.name, detail)

    def replay(candidate):
        result = execute(candidate, compiler, test_file=path)
        detail = result.get("failures", {}).get(label)
        if result.get("tests") == [label] and detail and diagnostic(detail) == diagnostic(failure):
            return detail
        return None

    require(replay(files), f"{label} does not reproduce in isolation")
    reduced = referenced_declarations(files, path)
    if replay(reduced):
        files = reduced
    # Try the largest groups first. Limit rebuilds on large workspaces.
    removable = [key for key in files if key not in (path, Path("package.blood"))]
    groups = [removable] if removable else []
    for _ in range(16):
        if not groups:
            break
        group = groups.pop()
        dropped = set(group)
        candidate = {key: code for key, code in files.items() if key not in dropped}
        if replay(candidate):
            files = candidate
        elif len(group) > 1:
            half = len(group) // 2
            groups.extend([group[:half], group[half:]])

    detail = replay(files)
    require(detail, f"{label} changed during reduction")
    version = subprocess.check_output([compiler, "--version"], text=True, timeout=10).strip()
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target.parent) as temp:
        stage = Path(temp) / "reproducer"
        for key, code in files.items():
            dest = stage / key
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(code, encoding="utf-8")
        write(stage / "case.json", dict(
            observation=row, test=label, failure=detail, rust=report["toolchain"],
            blood=version, command=f'blood test --engine native --db .replay-db "{path.name}"',
            environment={"BLOOD_NO_VERDICT_CACHE": "1"},
        ))
        require(not os.path.lexists(target), "reproducer directory exists")
        stage.rename(target)


def measure(args):
    report = read(args.port / "translation.json")
    require(report["parser"] == "rustc_driver", "expected a typed translation")
    files = package(args.port)
    inventory = {}
    records = {}
    active = {}
    for group in ("functions", "instances", "derived"):
        for item in report.get(group, []):
            name = item["name"]
            require(name not in records, f"ambiguous symbol {name}")
            records[name] = item
            if item["todo"] is not None:
                continue
            active[name] = item
            inventory[name] = dict(group=group, calls=item["calls"], rust=item["rust"],
                                   comparisons={}, reached_by=None)
    requested = set(args.probe)
    require(requested <= active.keys(), f"unknown or blocked symbols {sorted(requested - active.keys())}")
    observations = {}
    original = files.copy()
    expected = oracle_tests(args.rust_tests, files, active, observations) if args.rust_tests else {}
    requested.update(expected)
    suite = None
    if args.source:
        suite = suite_for(args.port, args)
        require(REPLAY not in files, "reserved replay file")
        files[REPLAY] = assertions(suite)
    if requested or suite:
        compiler = shutil.which("blood")
        require(compiler, "blood missing")
        baseline = native(files, compiler)
        failures = baseline["failures"]
        panics = {test: name for name, cases in expected.items()
                  for test, kind in cases.items() if kind == "panic"}
        if args.repro:
            for label, row in observations.items():
                if label in failures and label not in panics:
                    reproduce(args.repro, original, compiler, report, label, row, failures[label])
                    raise ValueError(f"{label} failed, reproducer saved to {args.repro}")
        require(panics.keys() == failures.keys(), f"unexpected native results: {failures}")
        for test, detail in failures.items():
            require("blood trap:" in detail, f"unexpected stop in {test}: {detail}")
            symbol = re.escape(panics[test].split(".")[-1])
            require(re.search(rf"\.{symbol}(?:#\w+)?\b", detail)
                    or forwarded_trap(files, active, panics[test], detail),
                    f"trap outside {panics[test]}: {detail}")
        if suite:
            label = f"{suite.namespace}.ba_replay"
            require(label in baseline["tests"], "missing Rust replay")
            for row in suite.rows:
                item = inventory[row["function"]]
                comparison = item["comparisons"].setdefault(label, dict(kind="value", samples=0))
                comparison["samples"] += 1
        for name in sorted(requested):
            item = inventory[name]
            item["generic"] = definition(files, active[name])[2]
            reached = probe(files, compiler, baseline, active[name])
            item["reached_by"] = reached
            for label, kind in expected.get(name, {}).items():
                require(label in reached, f"{label} did not enter {name}")
                item["comparisons"][label] = dict(kind=kind, samples=1)
    totals = {}
    for group in ("functions", "instances", "derived"):
        bodies = [item for item in inventory.values() if item["group"] == group]
        totals[group] = dict(total=len(report.get(group, [])), translated=len(bodies),
                             probed=sum(item["reached_by"] is not None for item in bodies),
                             reached=sum(bool(item["reached_by"]) for item in bodies),
                             compared=sum(bool(item["comparisons"]) for item in bodies))
    return dict(totals=totals, bodies=inventory, blockers=blockers(records))


def main(argv):
    parser = argparse.ArgumentParser(prog="ba.py body-coverage", description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("--probe", action="append", default=[], help="trace a translated symbol")
    parser.add_argument("--rust-tests", type=Path, help="trusted Rust oracle emitting JSON tests")
    parser.add_argument("--repro", type=Path, help="save the first failing non-panic Rust observation")
    parser.add_argument("--source", type=Path, help="replay a verified standalone Rust translation")
    parser.set_defaults(cases=None, function=None, exhaustive=None, boundaries=False,
                        threshold=[], spec=None, shuffle=None, contracts=None)
    args = parser.parse_args(argv)
    if args.repro:
        require(args.rust_tests, "--repro requires --rust-tests")
        require(not os.path.lexists(args.repro), "reproducer directory exists")
        require(not args.repro.resolve().is_relative_to(args.port.resolve()),
                "save the reproducer outside the port")
    print(json.dumps(measure(args)))
