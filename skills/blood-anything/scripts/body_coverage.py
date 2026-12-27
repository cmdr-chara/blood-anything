"""Measure Rust comparisons and runtime reachability in a typed translation."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
import shutil
import subprocess

from ba import read, require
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


def oracle_tests(binary, files, active):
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
        expected[name][f"{namespace}.{label}"] = kind
    for namespace, cases in tests.items():
        path = Path(f"ba_observations_{namespace}.blood")
        require(path not in files, "reserved observation file")
        files[path] = "\n\n".join([f"namespace {namespace}", *cases]) + "\n"
    return expected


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
    expected = oracle_tests(args.rust_tests, files, active) if args.rust_tests else {}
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
        require(panics.keys() == failures.keys(), f"unexpected native results: {failures}")
        for test, detail in failures.items():
            require("blood trap:" in detail, f"unexpected stop in {test}: {detail}")
            symbol = re.escape(panics[test].split(".")[-1])
            require(re.search(rf"\.{symbol}(?:#\w+)?\b", detail),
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
    parser.add_argument("--source", type=Path, help="replay a verified standalone Rust translation")
    parser.set_defaults(cases=None, function=None, exhaustive=None, boundaries=False,
                        threshold=[], spec=None, shuffle=None, contracts=None)
    print(json.dumps(measure(parser.parse_args(argv))))
