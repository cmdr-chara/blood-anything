"""Draft observed bounds, seal reviewed inputs, and emit runtime Blood contracts."""

import argparse
import base64
import json
import re
from pathlib import Path

from ba import digest, read, require
from verification_cases import Suite, in_range, literal


def save_new(path, value):
    data = (json.dumps(value, indent=2) + "\n").encode()
    with path.open("xb") as stream:
        stream.write(data)
    return digest(data)


def evidence(suite):
    recorded = [row for row in suite.rows if row["origin"] == "recorded"]
    return digest(json.dumps([suite.namespace, suite.functions, recorded]).encode())


def infer(suite, path):
    require(suite and not suite.contracts, "expected translated cases")

    def bounds(name, values, ty):
        return f"{name} >= {literal(min(values), ty)} && {name} <= {literal(max(values), ty)}"

    rules = {}
    for name, fn in suite.functions.items():
        types = list(fn["args"].values())
        if not types or fn.get("needs") or any(t.startswith("f") for t in types + [fn["result"]]):
            continue
        rows = [row for row in suite.rows if row["function"] == name]
        if not rows:
            continue
        inputs = [
            bounds(f"x{i}", [row["args"][i] for row in rows], ty) for i, ty in enumerate(types)
        ]
        results = [row["expected"] for row in rows]
        rules[name] = dict(requires=" && ".join(inputs), ensures=bounds("r", results, fn["result"]))
    require(rules, "no pure integer functions with arguments")
    draft = dict(evidence=evidence(suite), rules=rules)
    return dict(status="DRAFT", sha256=save_new(path, draft), **draft)


def validate_rules(rules):
    require(isinstance(rules, dict) and rules, "missing rules")
    for name, rule in rules.items():
        require(
            re.fullmatch(r"[a-z][a-z0-9_]*", name)
            and isinstance(rule, dict)
            and set(rule) == {"requires", "ensures"},
            "expected function rules with requires and ensures",
        )
        for expr in rule.values():
            require(
                isinstance(expr, str)
                and expr.strip()
                and re.fullmatch(r"[a-zA-Z0-9_. ()&|!<>=+\-*]+", expr),
                "use a single Blood predicate",
            )


def approved(suite, path):
    draft = unseal(path, "approve")
    require(draft["evidence"] == evidence(suite), "stale contract evidence")
    validate_rules(draft["rules"])
    suite.contracts = draft["rules"]


def wrappers(suite):
    covered = {row["function"] for row in suite.rows}
    require(suite.contracts.keys() <= covered, "unexercised contract")
    for name, rule in suite.contracts.items():
        fn = suite.functions[name]
        require(not fn.get("needs"), "contract requires a pure function")
        args = [f"x{i}" for i in range(len(fn["args"]))]
        params = ", ".join(f"{arg}: {ty}" for arg, ty in zip(args, fn["args"].values()))
        yield (
            f"fn ba_checked_{name}({params}) -> {fn['result']}\n"
            f"    requires {rule['requires']}\n"
            f"    ensures {{ r => {rule['ensures']} }} {{\n"
            f"    {name}({', '.join(args)})\n"
            "}"
        )


def cli_examples(spec):
    require(
        set(spec) == {"kind", "rules", "examples"}
        and isinstance(spec["rules"], dict)
        and isinstance(spec["examples"], list)
        and 0 < len(spec["examples"]) <= 1000,
        "expected CLI rules and 1..1000 examples",
    )
    rows = []
    seen = set()
    for example in spec["examples"]:
        name = example["rule"]
        rule = spec["rules"][name]
        require(
            name
            and isinstance(rule, dict)
            and rule
            and set(rule) <= {"exit", "stdout", "stderr"}
            and rule.keys().isdisjoint(example)
            and rule.keys() | example.keys()
            == {"rule", "args", "stdin", "exit", "stdout", "stderr"},
            "supply each observed field once, in the rule or the example",
        )
        case = {**example, **rule}
        require(
            isinstance(case["args"], list)
            and all(isinstance(x, str) and "\0" not in x for x in case["args"])
            and type(case["exit"]) is int
            and 0 <= case["exit"] <= 255
            and all(isinstance(case[key], str) for key in ("stdin", "stdout", "stderr")),
            "invalid CLI example",
        )
        key = (tuple(case["args"]), case["stdin"])
        require(key not in seen, "duplicate CLI input")
        seen.add(key)
        expected = dict(exit=case["exit"])
        for field in ("stdout", "stderr"):
            expected[field] = base64.b64encode(case[field].encode()).decode()
        rows.append(
            dict(
                rule=name,
                args=case["args"],
                stdin=case["stdin"],
                expected=expected,
                origin="frozen",
            )
        )
    require({row["rule"] for row in rows} == spec["rules"].keys(), "missing rule example")
    return Suite("", {}, rows)


def specification(spec):
    if spec.get("kind") == "cli":
        return cli_examples(spec)
    require(
        set(spec) == {"namespace", "functions", "rules", "examples"}
        and re.fullmatch(r"[a-z][a-z0-9_]*", spec["namespace"]),
        "expected namespace, functions, rules and examples",
    )
    functions = spec["functions"]
    validate_rules(spec["rules"])
    require(functions.keys() == spec["rules"].keys(), "missing function or rule")
    rows = []
    seen = set()

    def valid(value, ty):
        return type(value) is bool if ty == "bool" else in_range(value, ty)

    examples = spec["examples"]
    require(isinstance(examples, list) and 0 < len(examples) <= 5000, "expected 1..5000 examples")
    for example in examples:
        require(set(example) == {"function", "args", "expected"}, "invalid example")
        name, args = example["function"], example["args"]
        fn = functions[name]
        require(
            set(fn) == {"args", "result"}
            and isinstance(fn["args"], list)
            and isinstance(args, list)
            and len(args) == len(fn["args"])
            and all(valid(n, ty) for n, ty in zip(args, fn["args"]))
            and valid(example["expected"], fn["result"]),
            "invalid example signature",
        )
        key = (name, tuple(args))
        require(key not in seen, "duplicate example")
        seen.add(key)
        rows.append(dict(**example, origin="frozen"))
    require({row["function"] for row in rows} == functions.keys(), "missing examples")
    signatures = {
        name: dict(args=dict(enumerate(fn["args"])), result=fn["result"])
        for name, fn in functions.items()
    }
    return Suite(spec["namespace"], signatures, rows, spec["rules"])


def unseal(path, action):
    lock = read(path)
    payload = lock["payload"]
    require(
        lock["action"] == action and lock["sha256"] == digest(payload.encode()),
        "changed or wrong approval",
    )
    return json.loads(payload)


def frozen_suite(path):
    return specification(unseal(path, "freeze"))


def seal(argv):
    action = argv[0]
    parser = argparse.ArgumentParser(prog=f"ba.py {action}", description="Seal reviewed JSON")
    parser.add_argument("input", type=Path)
    parser.add_argument("--sha256", required=True, help="reviewed file SHA-256")
    parser.add_argument("--output", type=Path, required=True, help="new lock file")
    options = parser.parse_args(argv[1:])
    data = options.input.read_bytes()
    require(digest(data) == options.sha256, "reviewed digest differs")
    value = read(options.input)
    require(options.input.read_bytes() == data, "input changed")
    if action == "approve":
        require(set(value) == {"rules", "evidence"}, "expected inferred contract draft")
        validate_rules(value["rules"])
    else:
        specification(value)
    lock = dict(action=action, sha256=options.sha256, payload=data.decode())
    return dict(status="APPROVED", action=action, sha256=save_new(options.output, lock))
