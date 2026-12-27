"""Translate closed Ruby and Go functions. Planning never executes the source."""

import ast
import json
import re
import subprocess

from ba import digest, read, require
from cli_source import binary, block, children, identifier, quoted, reject
from conversion import build
from syntax_tree import LANG, field, parser, text

GO_TYPES = {"int": "i64", "int64": "i64", "bool": "bool", "string": "str"}


def single(node):
    parts = children(node)
    if len(parts) != 1:
        reject(node)
    return parts[0]


def go_type(node):
    if text(node) not in GO_TYPES:
        reject(node)
    return GO_TYPES[text(node)]


def signature(fn, supplied):
    ruby = fn.type == "method"
    inputs = {}
    params = field(fn, "parameters")
    types = None
    if supplied:
        args, sep, result = supplied.partition("->")
        types = args.split(",") if args else []
        require(
            sep and set(types + [result]) <= {"str", "bool", "i64"}, "invalid --types"
        )
    for param in children(params) if params else []:
        if ruby:
            names = [param]
            ty = "i64"
        else:
            if param.type != "parameter_declaration":
                reject(param)
            names = param.children_by_field_name("name")
            require(names, "expected named parameters")
            ty = go_type(field(param, "type"))
        for name in names:
            key = identifier(name)
            require(key not in inputs and key != "_", "duplicate or blank parameter")
            inputs[key] = ty
    if ruby:
        if types is not None:
            require(len(types) == len(inputs), "wrong --types arity")
            return dict(zip(inputs, types)), result
        return inputs, None
    require(
        field(fn, "result") and not field(fn, "type_parameters"),
        "expected scalar result",
    )
    actual = go_type(field(fn, "result"))
    if types is not None:
        require(
            types == list(inputs.values()) and result == actual,
            "signature disagrees with Go",
        )
    return inputs, actual


def source_file(path):
    lang = LANG[path.suffix]
    root = parser(lang).parse(path.read_bytes()).root_node
    require(not root.has_error, f"invalid {lang} syntax")
    functions = {}
    for node in children(root):
        if node.type == "package_clause":
            continue
        if node.type not in ("method", "function_declaration"):
            reject(node)
        name = identifier(field(node, "name"))
        require(name not in functions, "duplicate function")
        if lang == "go":
            require(
                name not in ("len", "int", "int64", "init", "main"), "reserved Go name"
            )
        functions[name] = node
    return lang, functions


def copied(code, kind):
    return f"({code}).clone()" if kind == "str" else code


class Lower:
    def __init__(self, fn, types):
        self.ruby = fn.type == "method"
        self.args, self.result = signature(fn, types)
        self.locals = self.args.copy()
        self.assigned = set()
        self.helpers = {}
        body = field(fn, "body")
        require(body, "missing body")
        lines, returns = self.statements(body, self.ruby)
        require(returns and self.result, "expected a result on every path")
        params, copies = [], []
        for key, ty in self.args.items():
            # Blood borrows arguments. Reassignments in Ruby and Go update a local copy.
            if key in self.assigned:
                params.append(f"arg_{key}: {ty}")
                copies.append(f"let v_{key}: {ty} = {copied('arg_' + key, ty)}")
            else:
                params.append(f"v_{key}: {ty}")
        port = f"pub fn port({', '.join(params)}) -> {self.result} " + block(copies + lines)
        self.code = "\n\n".join([*self.helpers.values(), port])

    def typed(self, node, expected):
        code, ty = self.expr(node)
        require(ty == expected, f"expected {expected}, got {ty}")
        return code

    def expr(self, node):
        kind, raw = node.type, text(node)
        if kind in (
            "expression_list",
            "parenthesized_expression",
            "parenthesized_statements",
        ):
            return self.expr(single(node))
        if kind == "identifier" and raw in self.locals:
            return "v_" + raw, self.locals[raw]
        if kind in ("integer", "int_literal") and re.fullmatch(r"0|[1-9][0-9]*", raw):
            require(int(raw) < 2**63, "integer outside i64")
            return raw + "i64", "i64"
        if kind in ("true", "false"):
            return raw, "bool"
        if kind in ("string", "interpreted_string_literal"):
            if raw[0] not in "\"'" or any(
                c.type == "interpolation" for c in children(node)
            ):
                reject(node)
            pattern = r"\\(?![\\'])" if raw.startswith("'") else r'\\(?![\\nrt"])'
            if re.search(pattern, raw) or "\n" in raw:
                reject(node)
            return quoted(ast.literal_eval(raw)), "str"
        if kind in ("binary", "binary_expression"):
            left = self.expr(field(node, "left"))
            right = self.expr(field(node, "right"))
            op = text(field(node, "operator"))
            if op in ("/", "%") and left[1] == right[1] == "i64":
                if not self.ruby:
                    return f"({left[0]} {op} {right[0]})", "i64"
                name = "floor_div" if op == "/" else "floor_mod"
                normal = "a / b" if op == "/" else "rem"
                adjusted = "a / b - 1" if op == "/" else "rem + b"
                self.helpers[name] = f"priv fn {name}(a: i64, b: i64) -> i64 " + block(
                    [
                        "let rem = a % b",
                        f"if rem != 0 && ((rem < 0) != (b < 0)) {{ {adjusted} }} else {{ {normal} }}",
                    ]
                )
                return f"{name}({left[0]}, {right[0]})", "i64"
            if op in ("<", "<=", ">", ">=") and left[1] != "i64":
                reject(node)
            return binary(op, left, right)
        if kind in ("unary", "unary_expression") and raw[0] in "-!":
            ty = "bool" if raw[0] == "!" else "i64"
            return f"({raw[0]}{self.typed(single(node), ty)})", ty
        if kind == "conditional":
            cond = self.typed(field(node, "condition"), "bool")
            yes, ty = self.expr(field(node, "consequence"))
            no = self.typed(field(node, "alternative"), ty)
            return f"if {cond} {{ {copied(yes, ty)} }} else {{ {copied(no, ty)} }}", ty
        if kind == "call_expression":
            name = text(field(node, "function"))
            arg = single(field(node, "arguments"))
            if name in ("int", "int64"):
                return self.typed(arg, "i64"), "i64"
            if name == "len":
                value = self.typed(arg, "str")
                return f"({value}).len().to_i64()", "i64"
        if kind == "call" and field(node, "receiver"):
            name = text(field(node, "method"))
            args = field(node, "arguments")
            if (
                field(node, "block")
                or (args and children(args))
                or text(field(node, "operator")) != "."
            ):
                reject(node)
            value = self.typed(field(node, "receiver"), "str")
            if name == "bytesize":
                return f"({value}).len().to_i64()", "i64"
            if name in ("length", "size"):
                self.helpers["points"] = """priv fn points(value: str) -> i64 {
    let n: i64 = 0
    for point in value.chars() { n += 1 }
    n
}"""
                return f"points({value})", "i64"
        reject(node)

    def statements(self, body, tail=False):
        previous = self.locals.copy()
        if body.type == "block" and children(body):
            body = single(body)
        nodes = children(body)
        lines = []
        returns = False
        for i, node in enumerate(nodes):
            require(not returns, "unreachable statement")
            line, returns = self.statement(node, tail and i == len(nodes) - 1)
            lines.append(line)
        self.locals = previous
        return lines, returns

    def statement(self, node, tail=False):
        kind = node.type
        if kind == "var_declaration":
            spec = single(node)
            if spec.type != "var_spec" or len(spec.children_by_field_name("name")) != 1:
                reject(spec)
            name = identifier(field(spec, "name"))
            require(name != "_" and name not in self.locals, "blank or shadowed variable")
            declared, value = field(spec, "type"), field(spec, "value")
            if value:
                code, ty = self.expr(value)
                require(not declared or ty == go_type(declared), "wrong initializer type")
            else:
                ty = go_type(declared)
                code = {"str": '""', "i64": "0", "bool": "false"}[ty]
            self.locals[name] = ty
            return f"let v_{name}: {ty} = {copied(code, ty)}", False
        if kind in ("if_statement", "if", "if_modifier"):
            if field(node, "initializer"):
                reject(node)
            cond = self.typed(field(node, "condition"), "bool")
            if kind == "if_modifier":
                require(not tail, "conditional may return nil")
                line, _ = self.statement(field(node, "body"))
                return f"if {cond} " + block([line]), False
            lines, yes = self.statements(field(node, "consequence"), tail)
            code = f"if {cond} " + block(lines)
            other = field(node, "alternative")
            if other:
                if other.type not in ("block", "else"):
                    reject(other)
                lines, no = self.statements(other, tail)
                return code + " else " + block(lines), yes and no
            return code, False
        if kind in ("while", "for_statement"):
            previous = self.locals.copy()
            init, step = [], []
            cond = field(node, "condition") if self.ruby else children(node)[0]
            if cond.type == "for_clause":
                start, update = field(cond, "initializer"), field(cond, "update")
                if (
                    not start
                    or not update
                    or update.type not in ("inc_statement", "dec_statement")
                ):
                    reject(cond)
                init.append(self.statement(start)[0])
                step.append(self.statement(update)[0])
                cond = field(cond, "condition")
            require(cond, "expected loop condition")
            check = self.typed(cond, "bool")
            lines, _ = self.statements(field(node, "body"))
            self.locals = previous
            loop = f"while {check} " + block(lines + step)
            return block(init + [loop]) if init else loop, False
        if kind in ("inc_statement", "dec_statement"):
            name = identifier(single(node))
            require(self.locals.get(name) == "i64", "expected integer local")
            self.assigned.add(name)
            op = "+" if kind == "inc_statement" else "-"
            return f"v_{name} {op}= 1", False
        if kind in (
            "assignment",
            "operator_assignment",
            "assignment_statement",
            "short_var_declaration",
        ):
            left = field(node, "left")
            name = identifier(left if self.ruby else single(left))
            require(name != "_", "blank variable")
            value, ty = self.expr(field(node, "right"))
            op = text(field(node, "operator")) or "="
            if kind == "short_var_declaration" or (
                kind == "assignment" and name not in self.locals
            ):
                require(name not in self.locals, "shadowed variable")
                self.locals[name] = ty
                line = f"let v_{name}: {ty} = {copied(value, ty)}"
            else:
                require(self.locals.get(name) == ty, "unknown variable or changed type")
                self.assigned.add(name)
                if ty == "str" and op == "+=":
                    value, ty = binary("+", (f"v_{name}", ty), (value, ty))
                    op = "="
                if op not in ("=", "+=", "-=", "*=") or (op != "=" and ty != "i64"):
                    reject(node)
                line = f"v_{name} {op} {copied(value, ty)}"
            if not tail:
                return line, False
            prefix, code = line + "\n", "v_" + name
        else:
            prefix = ""
            if kind in ("return", "return_statement"):
                node = single(single(node))
            elif not tail:
                reject(node)
            code, ty = self.expr(node)
        require(self.result in (None, ty), "inconsistent return type")
        self.result = ty
        return prefix + "return " + copied(code, ty), True


def plan_source(args):
    lang, functions = source_file(args.source)
    rows = []
    for name, fn in functions.items():
        if args.function and args.function != name:
            continue
        info = {"name": name}
        try:
            port = Lower(fn, args.types)
            info.update(
                decision="automatic",
                arity=len(port.args),
                inputs=list(port.args.values()),
                **{"return": port.result},
            )
        except ValueError as exc:
            info.update(decision="manual", reason=str(exc))
        rows.append(info)
    require(rows, "no matching function definition")
    return {"language": lang, "functions": rows}


def reference(args, lang, fn, cases, stage):
    data = None
    if lang == "ruby":
        command = [
            "ruby",
            "-rjson",
            "-e",
            """
load ARGV.fetch(0)
f = method(ARGV.fetch(1))
puts JSON.generate(JSON.parse(STDIN.read).map { |row| f.call(*row) })
""",
            args.source.resolve(),
            args.function,
        ]
        data = json.dumps(cases).encode()
    else:
        # Keep the original function bodies and compile a separate main in the same package.
        package = children(fn.parent)[0]
        require(package.type == "package_clause", "missing Go package")
        source = args.source.read_bytes()
        (stage / "source.go").write_bytes(b"package main" + source[package.end_byte :])
        calls = []
        for row in cases:
            literals = ", ".join(json.dumps(x, ensure_ascii=False) for x in row)
            calls.append(f"{args.function}({literals})")
        (stage / "probe.go").write_text(
            'package main\nimport ("encoding/json"; "os")\nfunc main() {\n'
            "json.NewEncoder(os.Stdout).Encode([]interface{}{"
            + ", ".join(calls)
            + "})\n}\n",
            encoding="utf-8",
        )
        command = ["go", "run", "source.go", "probe.go"]
    result = subprocess.run(
        command, input=data, cwd=stage, capture_output=True, timeout=90
    )
    require(
        result.returncode == 0 and not result.stderr,
        result.stderr.decode(errors="replace") or "reference failed",
    )
    values = json.loads(result.stdout)
    require(
        isinstance(values, list) and len(values) == len(cases),
        "invalid reference results",
    )
    return values


def argv_runner(types, result):
    inputs = []
    for i, ty in enumerate(types):
        arg = f"(std.sys.Env.arg({i}) ?? {{ return 2 }})"
        if ty == "i64":
            arg = f"std.num.parse_i64({arg})?"
        elif ty == "bool":
            arg = f'({arg} == "true")'
        inputs.append(arg)
    fails = "std.sys.IoError"
    if "i64" in types:
        fails += ", std.Malformed, std.Overflow"
    return f"""
pub fn main() -> u8 needs {{ std.sys.Env, std.sys.Stdio }} fails {{ {fails} }} {{
    let answer: {result} = port({", ".join(inputs)})
    std.sys.Stdio.write_out("$answer")?
    0
}}
"""


def valid(value, ty):
    if ty == "i64":
        return type(value) is int and -(2**63) <= value < 2**63
    if ty == "bool":
        return type(value) is bool
    return isinstance(value, str) and "\0" not in value


def encode(value):
    return value if isinstance(value, str) else str(value).lower()


def convert_source(args, root):
    from scalar_worker import runner

    lang, functions = source_file(args.source)
    require(args.function in functions, "no matching function")
    fn = functions[args.function]
    if args.port:
        inputs, result = signature(fn, args.types)
        require(result, "provide --types for a manual Ruby port")
        code = args.port.read_text(encoding="utf-8")
    else:
        lowered = Lower(fn, args.types)
        inputs, result, code = lowered.args, lowered.result, lowered.code
    types = list(inputs.values())
    cases = read(args.cases)
    require(isinstance(cases, list) and cases, "expected non-empty argument rows")
    for i, row in enumerate(cases):
        require(
            isinstance(row, list)
            and len(row) == len(types)
            and all(valid(x, t) for x, t in zip(row, types)),
            f"expected {types} in case {i}",
        )
    expected = reference(args, lang, fn, cases, root.parent)
    scalar = bool(types) and set(types) == {"i64"} and result != "str"
    binary = build(
        root, code + "\n" + (runner(len(types), result) if scalar else argv_runner(types, result))
    )
    if scalar:
        requests = "".join(" ".join(map(str, row)) + "\n" for row in cases)
        proc = subprocess.run(
            [binary, "--serve"],
            input=requests.encode(),
            capture_output=True,
            timeout=30,
        )
        require(not proc.returncode and not proc.stderr, "worker failed")
        actual = proc.stdout.split(b"\n")
        require(
            actual.pop() == b"" and len(actual) == len(cases), "wrong response count"
        )
    else:
        actual = []
        for row in cases:
            proc = subprocess.run(
                [binary, *map(encode, row)], capture_output=True, timeout=10
            )
            require(not proc.returncode and not proc.stderr, "worker failed")
            actual.append(proc.stdout)
    for i, (value, output) in enumerate(zip(expected, actual)):
        require(
            valid(value, result) and output == encode(value).encode(),
            f"result mismatch in case {i}",
        )
    return {
        "status": "PASS",
        "matched": len(cases),
        "arity": len(types),
        "inputs": types,
        "return": result,
        "binary": digest(binary.read_bytes()),
        "language": lang,
        "function": args.function,
        "transport": "serve" if scalar else "argv",
    }
