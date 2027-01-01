"""Audit one generated package and trace every MIR entry that needs no provider."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
CLI = HERE.parents[1] / "skills/blood-anything/scripts/ba.py"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def dependencies(name, graph):
    """Include nested helpers and cycles without counting the same import twice."""
    seen = set()
    todo = [name]
    imports = set()
    while todo:
        current = todo.pop()
        if current in seen:
            continue
        seen.add(current)
        row = graph[current]
        todo.extend(row["calls"])
        for service, symbols in row["mir"]["imports"].items():
            imports.update((service, symbol) for symbol in symbols)
    return imports


def trace(package, fixture, names):
    # Isolate the MIR tests from the ordinary test layer implementations.
    # body-coverage checks the baseline and inserts one trap per run, matching
    # the exact location of the trap in the requested entry point.
    with tempfile.TemporaryDirectory() as tmp:
        port = Path(tmp)
        for file in ("translation.json", "package.blood", "port.blood"):
            shutil.copyfile(package / file, port / file)
        shutil.copyfile(fixture, port / "mir_test.blood")
        command = [sys.executable, CLI, "body-coverage", port]
        for name in names:
            command.extend(("--probe", name))
        result = json.loads(subprocess.check_output(command))
    return {name: result["bodies"][name]["reached_by"] for name in names}


def audit(package, fixture, jobs=1):
    require(jobs >= 1, "jobs must be positive")
    report = json.loads((package / "translation.json").read_text())
    roots = [r for r in report["functions"] if "mir" in r]
    graph = {r["name"]: r for r in roots + report.get("mir_helpers", [])}
    require(len(graph) == len(roots) + len(report.get("mir_helpers", [])), "duplicate symbol")
    require(len(roots) == report["mir_translated"] > 0, "missing MIR roots")
    counts = {}
    alternatives = {}
    bindings = {}
    for root in roots:
        name = root["name"]
        imports = dependencies(name, graph)
        require({service for service, _ in imports} == set(root["needs"]), f"wrong effects for {name}")
        counts[name] = len(imports)
        alt = root["mir"].get("hosted_alternative")
        binding = root["mir"].get("native_binding")
        if binding:
            require(alt is not None, f"missing general implementation for {name}")
            bindings[name] = binding
        if alt is not None:
            require(not imports and root["mir"]["layout"], f"unexpected alternative for {name}")
            require(alt in graph and alt != name, f"missing hosted alternative for {name}")
            hosted = graph[alt]
            require(hosted["rust"] == root["rust"], f"wrong alternative for {name}")
            for key in ("params", "result", "tag"):
                require(hosted["mir"][key] == root["mir"][key], f"wrong {key} for {alt}")
            retained = dependencies(alt, graph)
            require(retained and {s for s, _ in retained} == set(hosted["needs"]),
                    f"wrong hosted effects for {alt}")
            alternatives[name] = alt
    free = [name for name, count in counts.items() if not count]
    require(len(free) == report["mir_host_free"], "wrong number of independent roots")
    require(len(roots) - len(free) == report["mir_requires_host"], "wrong host count")
    restricted = sum(bool(graph[name]["mir"]["layout"]) for name in free)
    require(restricted == report["mir_specialized"], "wrong specialization count")
    # Each worker gets its own package, compiler database and baseline.
    # Preserve the single-probe semantics even when distributing the work.
    reached = {}
    if free:
        jobs = min(jobs, len(free))
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            probes = [pool.submit(trace, package, fixture, free[i::jobs]) for i in range(jobs)]
            for probe in probes:
                reached.update(probe.result())
    missing = [name for name in free if not reached[name]]
    require(not missing, f"MIR entries not reached by fixtures: {missing}")
    return dict(host_free=len(free), specialized=restricted, hosted=len(roots) - len(free),
                distinct_imports=counts, hosted_alternatives=alternatives,
                native_bindings=bindings, reached_by={name: reached[name] for name in free})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("library", choices=sorted(f.stem for f in HERE.glob("*.blood")))
    parser.add_argument("--jobs", type=int, default=1, help="independent compiler processes")
    args = parser.parse_args()
    print(json.dumps(audit(args.port, HERE / f"{args.library}.blood", args.jobs), indent=2))
