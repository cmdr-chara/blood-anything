"""Discover scalar functions without sourcing scripts. Verify a persistent native worker."""

import json
from pathlib import Path
import re
import shutil
import subprocess

from ba import digest, read, require
from conversion import EXECUTABLE, build
from syntax_tree import field, parser, text


def clang(source):
    run = subprocess.run(
        ["clang", "-std=c11", "-fsyntax-only", "-Xclang", "-ast-dump=json", source],
        capture_output=True,
        timeout=30,
    )
    require(run.returncode == 0, run.stderr.decode(errors="replace"))
    for node in json.loads(run.stdout)["inner"]:
        if node["kind"] != "FunctionDecl" or "includedFrom" in node["loc"]:
            continue
        body = node.get("inner", [])
        if body and body[-1]["kind"] == "CompoundStmt":
            yield node


def c_expression(expr, params):
    kind = expr["kind"]
    items = expr.get("inner", [])
    if kind == "ImplicitCastExpr":
        require(
            expr["castKind"] in ("IntegralToBoolean", "LValueToRValue", "IntegralCast"),
            "unsupported cast",
        )
        if expr["castKind"] == "IntegralCast":
            require(
                expr["type"]["qualType"] in ("int64_t", "long", "long long"),
                "unsupported integer promotion",
            )
        return c_expression(items[0], params)
    if kind == "ParenExpr":
        return c_expression(items[0], params)
    if kind == "DeclRefExpr":
        ref = expr["referencedDecl"]["id"]
        require(ref in params, "non-parameter reference")
        return params[ref], "i64"
    if kind == "IntegerLiteral" and int(expr["value"]) < 2**63:
        return expr["value"] + "i64", "i64"
    if kind == "BinaryOperator":
        op = expr["opcode"]
        left, lt = c_expression(items[0], params)
        right, rt = c_expression(items[1], params)
        require(lt == rt, "mixed operands")
        if lt == "i64" and op in ("+", "-", "*"):
            require(
                expr["type"]["qualType"] in ("int64_t", "long", "long long"),
                "expected signed 64-bit arithmetic",
            )
            result = "i64"
        elif (lt == "i64" and op in ("<", "<=", "==", "!=", ">", ">=")) or (
            lt == "bool" and op in ("&&", "||")
        ):
            result = "bool"
        else:
            raise ValueError("unsupported operator")
        return f"({left} {op} {right})", result
    raise ValueError(f"unsupported C node {kind}")


def describe_c(node):
    *params, body = node["inner"]
    result = node["type"]["qualType"].split(" (")[0]
    info = {"name": node["name"], "decision": "manual"}
    if (
        not params
        or node.get("variadic")
        or result not in ("bool", "_Bool", "int64_t")
        or any(p["kind"] != "ParmVarDecl" or p["type"]["qualType"] != "int64_t" for p in params)
    ):
        info["reason"] = "requires int64_t arguments and bool or int64_t result"
        return info, None
    info["arity"] = len(params)
    info["return"] = "i64" if result == "int64_t" else "bool"
    try:
        statements = body.get("inner", [])
        require(
            len(statements) == 1 and statements[0]["kind"] == "ReturnStmt",
            "expected a single return expression",
        )
        names = {p["id"]: f"x{i}" for i, p in enumerate(params)}
        expr, ty = c_expression(statements[0]["inner"][0], names)
        require(ty == info["return"], "implicit result conversion")
    except ValueError as error:
        info["reason"] = str(error)
        return info, None
    info["decision"] = "automatic"
    signature = ", ".join(f"{name}: i64" for name in names.values())
    return info, f"pub fn port({signature}) -> {ty} {{ {expr} }}"


def discover(args):
    source = args.source.resolve()
    if source.suffix == ".c":
        yield from (describe_c(node) for node in clang(source))
        return
    require(source.suffix in (".sh", ".bash"), "expected C or Bash")
    tree = parser("bash").parse(source.read_bytes())
    require(not tree.root_node.has_error, "invalid Bash syntax")
    for node in tree.root_node.named_children:
        if node.type == "function_definition":
            yield (
                {
                    "name": text(field(node, "name")),
                    "decision": "manual",
                    "reason": "supply --types and a reviewed Blood --port",
                },
                None,
            )


def plan(args):
    if args.source.suffix in (".go", ".rb"):
        from function_source import plan_source

        return plan_source(args)
    functions = [
        info for info, _ in discover(args) if not args.function or info["name"] == args.function
    ]
    require(functions, "no matching function definition")
    return {"language": "c" if args.source.suffix == ".c" else "bash", "functions": functions}


def original(args, root, arity):
    name = args.function
    require(re.fullmatch(r"[A-Za-z_]\w*", name, re.ASCII), "invalid function name")
    source = args.source.resolve()
    if source.suffix != ".c":
        # Pass the file, function and inputs as data, never as shell text.
        script = 'file=$1; fn=$2; shift 2; source "$file" && declare -F "$fn" >/dev/null || exit 125; "$fn" "$@"'
        bash = shutil.which("bash")
        require(bash is not None, "Bash runtime not found")
        return [bash, "--noprofile", "--norc", "-c", script, "verify", source.as_posix(), name]
    inputs = ", ".join(f"strtoll(argv[{i + 1}], NULL, 10)" for i in range(arity))
    harness = f"""
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {{
    if (argc != {arity + 1}) return 125;
    printf("%lld\\n", (long long){name}({inputs}));
    return 0;
}}
"""
    binary = root.parent / "reference"
    proc = subprocess.run(
        ["clang", "-std=c11", "-include", source, "-xc", "-", "-o", binary],
        input=harness,
        text=True,
        capture_output=True,
        timeout=30,
    )
    require(proc.returncode == 0, proc.stderr)
    return [binary]


def observe(command, case, bash_predicate):
    run = subprocess.run([*command, *map(str, case)], capture_output=True, timeout=5)
    require(not run.stderr, "unexpected stderr from original")
    if bash_predicate:
        require(run.returncode in (0, 1) and not run.stdout, "expected silent Bash predicate")
        return run.returncode == 0
    require(
        run.returncode == 0 and re.fullmatch(rb"-?[0-9]+(?:\r?\n)?", run.stdout),
        "expected successful integer output",
    )
    return int(run.stdout)


def runner(arity, result):
    inputs = ", ".join(f"std.num.parse_i64(fields[{i}])?" for i in range(arity))
    return (
        """
pub fn main() -> u8 needs { std.sys.Env, std.sys.Stdio }
    fails { std.Malformed, std.Overflow, std.sys.IoError } {
    if (std.sys.Env.arg(0) ?? "") != "--serve" { return 2 }
    let chunk = std.bytes.Bytes.new()
    let line = std.bytes.Bytes.new()
    while true {
        chunk.clear()
        if std.sys.Stdio.read_in(mut chunk)? == 0 { break }
        for byte in chunk.view_of() {
            if byte == 10 {
                let fields = line.to_str()?.split(" ")
                if fields.len() != ARITY { return 2 }
                let answer: RESULT = port(INPUTS)
                std.sys.Stdio.write_out("$answer\\n")?
                line.clear()
            } else {
                if line.len() >= LIMIT { return 2 }
                line.push_byte(byte)
            }
        }
    }
    if line.is_empty() { 0 } else { 2 }
}
""".replace("INPUTS", inputs)
        .replace("ARITY", str(arity))
        .replace("RESULT", result)
        .replace("LIMIT", str(arity * 21))
    )


def convert(args, root):
    if args.source.suffix in (".go", ".rb"):
        from function_source import convert_source

        return convert_source(args, root)
    matches = [(info, code) for info, code in discover(args) if info["name"] == args.function]
    require(len(matches) == 1, "expected one function definition")
    info, generated = matches[0]
    bash = args.source.suffix != ".c"
    if bash:
        require(
            re.fullmatch(r"i64(,i64)*->(bool|i64)", args.types or ""),
            "expected --types i64,...->bool or i64",
        )
        params, result = args.types.split("->")
        arity = len(params.split(","))
    else:
        require("arity" in info, info.get("reason", "unsupported C signature"))
        arity, result = info["arity"], info["return"]
        if args.types:
            require(
                args.types == ",".join(["i64"] * arity) + "->" + result,
                "signature disagrees with C",
            )
    port = args.port.read_text(encoding="utf-8") if args.port else generated
    require(port, "supply a Blood --port defining port")
    cases = read(args.cases)
    require(isinstance(cases, list) and cases, "expected non-empty argument rows")
    for row in cases:
        require(
            isinstance(row, list)
            and len(row) == arity
            and all(type(x) is int and -(2**63) <= x < 2**63 for x in row),
            f"expected {arity} i64 inputs",
        )
    binary = build(root, port + "\n" + runner(arity, result))
    command = original(args, root, arity)
    expected = [observe(command, row, bash and result == "bool") for row in cases]
    requests = "".join(" ".join(map(str, row)) + "\n" for row in cases)
    run = subprocess.run(
        [binary, "--serve"], input=requests.encode(), capture_output=True, timeout=30
    )
    require(run.returncode == 0 and not run.stderr, "worker failed")
    lines = run.stdout.splitlines(keepends=True)
    require(len(lines) == len(cases), "wrong response count")
    for i, (value, line) in enumerate(zip(expected, lines)):
        if result == "bool":
            value = bool(value)
        require(line == (str(value).lower() + "\n").encode(), f"result mismatch in case {i}")
    return {
        "status": "PASS",
        "matched": len(cases),
        "arity": arity,
        "return": result,
        "binary": digest(binary.read_bytes()),
    }


def export(args, root):
    report = read(args.source / "report.json")
    require(report["status"] == "PASS" and "binary" in report, "expected verified worker")
    require(report.get("transport") != "argv", "export requires an integer-input scalar worker")
    binary = root / EXECUTABLE
    shutil.copy2(args.source / EXECUTABLE, binary)
    require(digest(binary.read_bytes()) == report["binary"], "worker changed since comparison")
    shutil.copyfile(Path(__file__).with_name("session.mjs"), root / "index.mjs")
    return report
