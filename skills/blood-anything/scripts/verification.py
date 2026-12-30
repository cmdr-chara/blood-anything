"""Rebuild a Blood package in isolation and run its tests and translation samples."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

import ba
import verification_report as receipts
from ba import require
from verification_cases import assertions, suite_for
from verification_rules import approved, infer, seal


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


def run_cli(root, compiler, rows, corrupt):
    binary = root.parent / "command"
    build = subprocess.run(
        [compiler, "build", "--db", root.parent / "db", "-o", binary],
        cwd=root,
        capture_output=True,
        text=True,
        timeout=120,
        env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
    )
    if build.returncode:
        return dict(executed=0, error=(build.stdout + build.stderr)[:1200])
    tests = []
    failures = {}
    for index, row in enumerate(rows):
        label = f"{row['rule']}-{index}"
        try:
            actual, _ = ba.execute(
                root, [binary, *row["args"]], dict(id=label, stdin=row["stdin"]), 10
            )
        except ValueError as error:
            return dict(executed=len(tests), error=str(error))
        tests.append(label)
        expected = dict(row["expected"])
        if corrupt and not index:
            expected.update(
                exit=expected["exit"] ^ 1,
                stdout="" if expected["stdout"] else "AA==",
                stderr="" if expected["stderr"] else "AA==",
            )
        try:
            ba.verify(actual, expected, label)
        except ValueError as error:
            failures[label] = str(error)
    return dict(executed=len(tests), tests=tests, failures=failures)


def execute(files, compiler, cli=None, corrupt=False, *, test_file=None):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "package"
        for path, code in files.items():
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(code, encoding="utf-8")
        try:
            if cli:
                return run_cli(root, compiler, cli, corrupt)
            command = [compiler, "test", "--engine", "native", "--json", "--db", Path(tmp) / "db"]
            if test_file is not None:
                command.append(test_file)
            run = subprocess.run(
                command,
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
    if any(
        "assert failed" in detail
        or "requires_violation" in detail
        or "ensures_violation" in detail
        or ": different " in detail
        for detail in failures
    ):
        return "detected"
    return "inconclusive"


def mutations(files, compiler, baseline, limit, cli):
    count = 0
    for path, code in files.items():
        if path == REPLAY or path.name in ("package.blood", "exports.blood"):
            continue
        for match in sites(code):
            if count == limit:
                return
            start = match.start()
            replacement = REPLACE[match[0]]
            mutated = code[:start] + replacement + code[match.end() :]
            result = execute({**files, path: mutated}, compiler, cli)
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


def verify(options, files, compilers):
    root = options.port
    compiler = compilers[0]["path"]
    suite = suite_for(root, options)
    cli = None
    if suite:
        if options.contracts:
            approved(suite, options.contracts)
        if options.shuffle is not None:
            suite.shuffle(options.shuffle)
        if suite.namespace:
            require(REPLAY not in files, "reserved test file")
            files[REPLAY] = assertions(suite)
        else:
            cli = suite.rows + (suite.reordered or [])
    result = execute(files, compiler, cli)
    report = dict(status="FAIL", samples=len(suite.rows) if suite else 0, baseline=result)
    if suite:
        report.update(
            origins=Counter(row["origin"] for row in suite.rows),
            reordered=len(suite.reordered or []),
            contracts=list(suite.contracts or {}),
        )
    if result.get("error") or result["failures"]:
        return report
    if suite and not cli:
        require(f"{suite.namespace}.ba_replay" in result["tests"], "missing replay")
    if len(compilers) == 2:
        second = execute(files, compilers[1]["path"], cli)
        report.update(against=second)
        if second.get("error") or second["failures"]:
            return report
        if sorted(second["tests"]) != sorted(result["tests"]):
            report.update(error="different test inventory")
            return report
    if options.action == "mutate":
        rows = list(mutations(files, compiler, result, options.limit, cli))
        counts = Counter(row["status"] for row in rows)
        report.update(
            mutants=rows, **{key: counts[key] for key in ("detected", "survived", "inconclusive")}
        )
        if not rows or options.strict and counts["detected"] != len(rows):
            return report
    if options.action == "calibrate":
        require(suite, "calibration needs translation samples or frozen examples")
        if not cli:
            files[REPLAY] = assertions(suite, corrupt=True)
        damaged = execute(files, compiler, cli, corrupt=True)
        report.update(induced=damaged)
        if classify(result, damaged) != "detected":
            return report
        if cli:
            if "different exit, stdout, stderr" not in damaged["failures"].get(
                result["tests"][0], ""
            ):
                return report
        elif "assert failed" not in damaged["failures"].get(f"{suite.namespace}.ba_replay", ""):
            return report
    report["status"] = "PASS"
    return report


def main(argv):
    action = argv[0]
    if action in ("approve", "freeze"):
        print(json.dumps(seal(argv)))
        return
    parser = argparse.ArgumentParser(prog=f"ba.py {action}", description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("--source", type=Path, help="original Rust file for typed ports")
    parser.add_argument("--cases", type=Path, help="independent function/args rows")
    parser.add_argument("--function", help="restrict additional inputs to one export")
    parser.add_argument(
        "--exhaustive",
        nargs=2,
        type=int,
        metavar=("MIN", "MAX"),
        help="inclusive Cartesian product over integer parameters",
    )
    parser.add_argument("--boundaries", action="store_true", help="probe comparison thresholds")
    parser.add_argument(
        "--threshold", action="append", type=int, default=[], help="probe N-1, N and N+1"
    )
    parser.add_argument("--shuffle", type=int, help="also replay in a different order with SEED")
    policy = parser.add_mutually_exclusive_group()
    policy.add_argument("--contracts", type=Path, help="approved runtime contract lock")
    policy.add_argument("--spec", type=Path, help="frozen rules and examples for a new program")
    if action == "infer":
        parser.add_argument("--output", type=Path, required=True, help="new draft JSON")
    else:
        evidence = parser.add_mutually_exclusive_group()
        evidence.add_argument(
            "--output", type=Path, help="new report directory (JSON, JUnit and SVG)"
        )
        evidence.add_argument(
            "--check-report", type=Path, help="validate a previous passing report"
        )
    if action == "verify":
        parser.add_argument("--against", help="second Blood compiler executable")
    if action == "mutate":
        parser.add_argument("--limit", default=20, type=int, help="maximum sites (1..500)")
        parser.add_argument(
            "--strict", action="store_true", help="fail on survivors or inconclusive results"
        )
    options = parser.parse_args(argv[1:])
    options.action = action
    if action == "infer":
        require(
            not options.contracts and not options.spec and options.shuffle is None,
            "infer needs uncontracted samples",
        )
        print(json.dumps(infer(suite_for(options.port, options), options.output)))
        return
    if action == "mutate":
        require(1 <= options.limit <= 500, "invalid limit")
    files = package(options.port)
    identity = receipts.identity(options, files)
    if options.check_report:
        print(json.dumps(receipts.check(options.check_report, identity)))
        return
    if options.output:
        require(not os.path.lexists(options.output), "report directory exists")
    report = verify(options, files, identity["tools"]["compilers"])
    if options.output:
        require(
            identity == receipts.identity(options, package(options.port)),
            "inputs changed during verification",
        )
    report.update(identity)
    report["checksum"] = receipts.checksum(report)
    if options.output:
        receipts.publish(options.output, report)
    print(json.dumps(report))
    if report["status"] != "PASS":
        raise SystemExit(1)
