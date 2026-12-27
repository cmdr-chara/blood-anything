"""Rebuild a Blood package in isolation and run its tests and translation samples."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from ba import require
from verification_cases import assertions, suite_for


REPLACE = {
    "+": "-",
    "-": "+",
    "*": "+",
    "/": "*",
    "%": "/",
    "<": "<=",
    ">": ">=",
    "<=": "<",
    ">=": ">",
    "==": "!=",
    "!=": "==",
    "&&": "||",
    "||": "&&",
    "true": "false",
    "false": "true",
}
TOKEN = re.compile(
    r'//[^\n]*|/\*|r(#*)"|"(?:[^"\\]|\\.)*"|'
    r"'(?:[^'\\]|\\.)*'|\w+|->|=>|<<|>>|&&|\|\||[=!<>+\-*/%]=|\S"
)


def tokens(code):
    pos = 0
    while match := TOKEN.search(code, pos):
        pos = match.end()
        token = match[0]
        if token == "/*":
            depth = 1
            while depth:
                delimiter = re.compile(r"/\*|\*/").search(code, pos)
                require(delimiter, "unterminated comment")
                depth += 1 if delimiter[0] == "/*" else -1
                pos = delimiter.end()
        elif match[1] is not None:
            end = '"' + match[1]
            pos = code.index(end, pos) + len(end)
        elif not token.startswith(("//", '"', "'")):
            yield match


def sites(code):
    # Ignore top-level declarations, tests, service lists and postconditions.
    depth = 0
    body = None
    signature = False
    previous = ""
    for match in tokens(code):
        token = match[0]
        if token == "fn" and not depth:
            signature = True
        elif token == "{":
            if signature and not depth and previous not in ("from", "needs", "fails", "ensures"):
                body = depth
                signature = False
            depth += 1
        elif token == "}":
            depth -= 1
            if depth == body:
                body = None
        elif body is not None and token in REPLACE:
            yield match
        previous = token


def package(root):
    require(root.is_dir() and not root.is_symlink(), "expected a regular package directory")
    files = {}
    for path in sorted(root.rglob("*.blood")):
        relative = path.relative_to(root)
        if any(part.startswith(".") for part in relative.parts):
            continue
        require(path.is_file() and not path.is_symlink(), "linked Blood source")
        files[relative] = path.read_text(encoding="utf-8")
    require(Path("package.blood") in files, "missing package.blood")
    return files


def execute(files, compiler):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "package"
        for path, code in files.items():
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(code, encoding="utf-8")
        try:
            run = subprocess.run(
                [compiler, "test", "--engine", "native", "--json", "--db", Path(tmp) / "db"],
                cwd=root,
                capture_output=True,
                timeout=120,
                text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            report = json.loads(run.stdout)
            executed = report["executed"]
            require(
                executed > 0
                and executed == report["picked"] == len(report["choices"])
                and executed == report["passed"] + report["failed"]
                and not any(report[key] for key in ("cached", "skipped", "refused", "omitted")),
                "missing, skipped or cached tests",
            )
            failures = {}
            tests = []
            for item in report["choices"]:
                observation = item["observation"]
                tests.append(item["name"])
                require(observation["ran"] and not item["cached"], "test did not run")
                if observation["stop"] != "Complete":
                    failures[item["name"]] = observation["detail"][:1500]
            require(
                len(failures) == report["failed"]
                and bool(run.returncode) == bool(failures)
                and report["ok"] == (not failures),
                "inconsistent compiler verdict",
            )
            return dict(executed=executed, tests=tests, failures=failures)
        except subprocess.TimeoutExpired:
            return dict(executed=0, error="timeout")
        except (KeyError, ValueError, TypeError) as error:
            detail = (run.stderr or run.stdout)[:1200]
            return dict(executed=0, error=f"{error}: {detail}")


def classify(baseline, result):
    if result.get("tests") != baseline["tests"]:
        return "inconclusive"
    failures = result["failures"].values()
    if not failures:
        return "survived"
    if any("assert failed" in detail or "_violation" in detail for detail in failures):
        return "detected"
    return "inconclusive"


def mutations(files, compiler, baseline, limit):
    count = 0
    for path, code in files.items():
        if path.name in ("package.blood", "exports.blood"):
            continue
        for match in sites(code):
            if count == limit:
                return
            start = match.start()
            replacement = REPLACE[match[0]]
            mutated = code[:start] + replacement + code[match.end() :]
            result = execute({**files, path: mutated}, compiler)
            yield dict(
                file=str(path),
                line=code.count("\n", 0, start) + 1,
                column=start - code.rfind("\n", 0, start),
                before=match[0],
                after=replacement,
                status=classify(baseline, result),
                **result,
            )
            count += 1


REPLAY = Path("ba_replay.blood")


def verify(options):
    root = options.port
    compiler = shutil.which("blood")
    require(compiler, "blood missing")
    compiler = Path(compiler).resolve()
    files = package(root)
    suite = suite_for(root, options)
    if suite:
        require(REPLAY not in files, "reserved test file")
        replay = assertions(suite)
        files[REPLAY] = replay
    result = execute(files, compiler)
    report = dict(status="FAIL", samples=len(suite.rows) if suite else 0, baseline=result)
    if result.get("error") or result["failures"]:
        return report
    if suite:
        require(f"{suite.namespace}.ba_replay" in result["tests"], "missing replay")
    if options.action == "mutate":
        rows = list(mutations(files, compiler, result, options.limit))
        counts = Counter(row["status"] for row in rows)
        report.update(
            mutants=rows, **{key: counts[key] for key in ("detected", "survived", "inconclusive")}
        )
        if not rows or options.strict and counts["detected"] != len(rows):
            return report
    if options.action == "calibrate":
        require(suite, "calibration needs translation samples")
        files[REPLAY] = assertions(suite, corrupt=True)
        damaged = execute(files, compiler)
        report.update(induced=damaged)
        if classify(result, damaged) != "detected":
            return report
    report["status"] = "PASS"
    return report


def main(argv):
    action = argv[0]
    parser = argparse.ArgumentParser(prog=f"ba.py {action}", description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("--source", type=Path, help="original Rust file for typed ports")
    if action == "mutate":
        parser.add_argument("--limit", default=20, type=int, help="maximum sites (1..500)")
        parser.add_argument(
            "--strict", action="store_true", help="fail on survivors or inconclusive results"
        )
    options = parser.parse_args(argv[1:])
    options.action = action
    if action == "mutate":
        require(1 <= options.limit <= 500, "invalid limit")
    report = verify(options)
    print(json.dumps(report))
    if report["status"] != "PASS":
        raise SystemExit(1)
