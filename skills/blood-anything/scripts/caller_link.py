"""Verify and switch a single pure Python or ECMAScript function to a local worker."""

import argparse
import base64
import json
import os
from pathlib import Path
import stat
import tempfile
from textwrap import indent

from ba import digest, read, require
from cli_source import children, identifier
from function_protocol import checked_worker, compare, parse, unbase64
from syntax_tree import LANG, field, parser, text


def python_body(path, report, params, shadow):
    types = report.get("inputs", ["i64"] * report["arity"])
    serve = report.get("transport", "serve") == "serve"
    result = report["return"]
    body = f"""import hashlib
import subprocess
from pathlib import Path

binary = Path(__file__).resolve().parent / {path!r}
if hashlib.sha256(binary.read_bytes()).hexdigest() != {report["binary"]!r}:
    raise RuntimeError("Blood worker changed")
args = []
for value, kind in zip(values, {types!r}):
    if kind == "i64" and type(value) is int and -(2**63) <= value < 2**63:
        args.append(str(value))
    elif kind == "bool" and type(value) is bool:
        args.append(str(value).lower())
    elif kind == "str" and type(value) is str and "\\0" not in value:
        args.append(value)
    else:
        raise TypeError("Invalid Blood argument")
"""
    if serve:
        body += """run = subprocess.run([binary, "--serve"], input=(" ".join(args) + "\\n").encode(),
                     capture_output=True, check=True, timeout=10)
"""
    else:
        body += """run = subprocess.run([binary, *args], stdin=subprocess.DEVNULL,
                     capture_output=True, check=True, timeout=10)
"""
    body += """if run.stderr:
    raise RuntimeError("Unexpected Blood stderr")
raw = run.stdout.decode()
"""
    if serve:
        body += 'raw = raw.removesuffix("\\n")\n'
    if result == "bool":
        body += 'return {"true": True, "false": False}[raw]'
    elif result == "i64":
        body += "return int(raw)"
    else:
        body += "return raw"
    wrapper = "def _ba_worker(values):\n" + indent(body, "    ") + "\n"
    call = f"_ba_worker([{params}])"
    if not shadow:
        return wrapper + "return " + call
    return wrapper + f"""import sys as _ba_sys
_ba_result = _ba_original({params})
try:
    _ba_value = {call}
    if type(_ba_result) is not type(_ba_value) or _ba_result != _ba_value:
        print("Blood shadow mismatch", file=_ba_sys.stderr)
except Exception:
    print("Blood shadow failed", file=_ba_sys.stderr)
return _ba_result"""


def js_body(path, report, params, shadow):
    types = report.get("inputs", ["i64"] * report["arity"])
    serve = report.get("transport", "serve") == "serve"
    body = f"""const fs = process.getBuiltinModule("node:fs");
const crypto = process.getBuiltinModule("node:crypto");
const cp = process.getBuiltinModule("node:child_process");
const binary = process.getBuiltinModule("node:path").resolve(import.meta.dirname, {json.dumps(path)});
if (crypto.createHash("sha256").update(fs.readFileSync(binary)).digest("hex") !== "{report['binary']}") {{
    throw new Error("Blood worker changed");
}}
const kinds = {json.dumps(types)};
const args = values.map((x, i) => {{
    if (kinds[i] === "i64" && (Number.isSafeInteger(x) || typeof x === "bigint")) {{
        if (!Object.is(x, -0) && BigInt.asIntN(64, BigInt(x)) === BigInt(x)) return String(x);
    }}
    if (kinds[i] === "bool" && typeof x === "boolean") return String(x);
    if (kinds[i] === "str" && typeof x === "string" && !x.includes("\\0") && x.isWellFormed()) return x;
    throw new TypeError("Invalid Blood argument");
}});
"""
    if serve:
        body += """const run = cp.spawnSync(binary, ["--serve"], {input: args.join(" ") + "\\n", timeout: 10000});
"""
    else:
        body += """const run = cp.spawnSync(binary, args, {timeout: 10000});
"""
    body += """if (run.error || run.status !== 0 || run.stderr.length) throw new Error("Blood worker failed");
const raw = new TextDecoder("utf-8", {fatal: true, ignoreBOM: true}).decode(run.stdout);
"""
    if report["return"] == "bool":
        body += 'return raw.trimEnd() === "true";'
    elif report["return"] == "i64":
        body += """const value = BigInt(raw);
return Number.isSafeInteger(Number(value)) ? Number(value) : value;"""
    else:
        body += "return raw;"
    wrapper = "function _ba_worker(values) {\n" + indent(body, "    ") + "\n}\n"
    call = f"_ba_worker([{params}])"
    if not shadow:
        return wrapper + "return " + call + ";"
    return wrapper + f"""const _ba_result = _ba_original({params});
try {{
    if (!Object.is(_ba_result, {call})) console.error("Blood shadow mismatch");
}} catch {{
    console.error("Blood shadow failed");
}}
return _ba_result;"""


def rewrite(source, data, name, binary, report, shadow):
    require(source.suffix in (".py", ".js", ".mjs"), "expected Python or JavaScript module")
    python = source.suffix == ".py"
    root = parser(LANG[source.suffix]).parse(data).root_node
    require(not root.has_error and b"_ba_" not in data, "syntax error or reserved _ba_ prefix")
    matches = []
    for item in children(root):
        fn = item if python else field(item, "declaration")
        if (
            fn
            and fn.type in ("function_definition", "function_declaration")
            and text(field(fn, "name")) == name
        ):
            matches.append((item, fn))
    require(len(matches) == 1, "expected one plain top-level def or named export function")
    item, fn = matches[0]
    require(
        not text(fn).startswith("async ") and (python or text(item).startswith("export function ")),
        "expected a synchronous declaration",
    )
    parameters = []
    for param in children(field(fn, "parameters")):
        if param.type == "typed_parameter":
            param = children(param)[0]
        parameters.append(identifier(param))
    require(len(parameters) == report["arity"], "arity mismatch")
    params = ", ".join(parameters)
    path = os.path.relpath(binary, source.parent)
    name_node = field(fn, "name")
    body = field(fn, "body")
    if python:
        head = data[fn.start_byte : body.start_byte].rstrip()
        generated = b"\n" + indent(python_body(path, report, params, shadow), "    ").encode()
    else:
        head = data[item.start_byte : body.start_byte]
        generated = b"{\n" + indent(js_body(path, report, params, shadow), "    ").encode() + b"\n}"
    original = b""
    if shadow:
        original = (
            data[fn.start_byte : name_node.start_byte]
            + b"_ba_original"
            + data[name_node.end_byte : fn.end_byte]
            + b"\n\n"
        )
    return data[: item.start_byte] + original + head + generated + data[item.end_byte :]


def replace(source, content, expected):
    with tempfile.NamedTemporaryFile(dir=source.parent, delete=False) as handle:
        stage = Path(handle.name)
        try:
            handle.write(content)
            handle.close()
            stage.chmod(stat.S_IMODE(source.stat().st_mode))
            require(
                not source.is_symlink() and digest(source.read_bytes()) == expected,
                "source changed during operation",
            )
            stage.replace(source)
        finally:
            stage.unlink(missing_ok=True)


def activate(source, state, name, target, cases, shadow):
    require(not os.path.lexists(state), "already linked, restore first")
    data = source.read_bytes()
    report, binary = checked_worker(target)
    rows = parse(cases.read_bytes())
    linked = rewrite(source, data, name, binary, report, shadow)
    result = compare(source, name, target, "port", rows, pure=True)
    # Exercise the generated module before switching the caller.
    with tempfile.NamedTemporaryFile(
        dir=source.parent, suffix=source.suffix, delete=False
    ) as stage:
        test = Path(stage.name)
        try:
            stage.write(linked)
            stage.close()
            compare(test, name, target, "port", rows, pure=True)
        finally:
            test.unlink(missing_ok=True)
    require(checked_worker(target)[0] == report, "worker changed during comparison")
    record = {
        "original": base64.b64encode(data).decode(),
        "before": digest(data),
        "after": digest(linked),
    }
    with tempfile.NamedTemporaryFile(dir=source.parent, mode="w", delete=False) as backup:
        temp = Path(backup.name)
        try:
            json.dump(record, backup)
            backup.close()
            os.link(temp, state)
        finally:
            temp.unlink(missing_ok=True)
    try:
        replace(source, linked, record["before"])
    except (OSError, ValueError):
        state.unlink()
        raise
    return {**result, "mode": "shadow" if shadow else "active"}


def restore(source, state):
    require(state.is_file() and not state.is_symlink(), "no saved caller")
    record = read(state)
    data = unbase64(record["original"])
    require(digest(data) == record["before"], "corrupt backup")
    current = digest(source.read_bytes())
    if current != record["before"]:
        require(current == record["after"], "linked caller changed, refusing to overwrite edits")
        replace(source, data, current)
    state.unlink()
    return {"status": "RESTORED"}


def main(argv):
    action = argv[0]
    p = argparse.ArgumentParser(prog="ba.py " + action, description=__doc__)
    p.add_argument("source", type=Path)
    if action == "activate":
        p.add_argument("name")
        p.add_argument("worker", type=Path)
        p.add_argument("--cases", required=True, type=Path)
        p.add_argument(
            "--shadow", action="store_true", help="return original and report drift to stderr"
        )
    args = p.parse_args(argv[1:])
    source = args.source.absolute()
    require(source.is_file() and not source.is_symlink(), "expected regular source file")
    state = source.with_name("." + source.name + ".ba-link.json")
    lock = state.with_suffix(".lock")
    lock.mkdir()
    try:
        if action == "restore":
            result = restore(source, state)
        else:
            result = activate(
                source, state, args.name, args.worker.resolve(), args.cases, args.shadow
            )
    finally:
        lock.rmdir()
    print(json.dumps(result))
