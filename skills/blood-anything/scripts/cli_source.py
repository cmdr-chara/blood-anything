"""Lower a closed subset of Python and ECMAScript CLI modules to Blood."""

import ast
from dataclasses import dataclass
import os
import re
from textwrap import indent

from ba import require
from syntax_tree import LANG, field, parser, text


def children(node):
    return [child for child in node.named_children if child.type != "comment"]


def reject(node):
    raise ValueError(
        f"unsupported {node.type} on line {node.start_point.row + 1}: {text(node)[:90]}"
    )


def identifier(node):
    if node.type != "identifier" or not re.fullmatch(r"[A-Za-z_]\w*", text(node), re.ASCII):
        reject(node)
    return text(node)


def literal(node):
    if node.type != "string":
        reject(node)
    raw = text(node)
    if raw[0] not in "'\"" or raw.startswith(("'''", '"""')):
        reject(node)
    if re.search(r'\\(?!["\'\\nrt])', raw):
        reject(node)
    return ast.literal_eval(raw)


def quoted(value):
    return (
        '"'
        + "".join(
            ch if ch.isprintable() and ch not in '"\\$' else f"\\u{{{ord(ch):x}}}" for ch in value
        )
        + '"'
    )


def block(lines):
    return "{\n" + indent("\n".join(lines), "    ") + "\n}"


def binary(op, left, right):
    a, at = left
    b, bt = right
    require(at == bt, "mixed operand types")
    if op in ("==", "!=", "<", ">", "<=", ">=") or (at == "bool" and op in ("&&", "||")):
        return f"({a} {op} {b})", "bool"
    if at == "i64" and op in ("+", "-", "*"):
        return f"({a} {op} {b})", at
    if at == "str" and op == "+":
        return f"{{ let joined: str = ({a}).clone()\njoined.push({b})\njoined }}", at
    raise ValueError(f"unsupported {at} operator {op}")


@dataclass
class Function:
    module: dict
    parameters: list
    body: object
    exported: bool


class Program:
    def __init__(self, entry):
        self.entry = entry
        self.python = entry.suffix == ".py"
        self.modules = {}
        self.active = set()
        self.definitions = []
        self.needs_width = False
        self.needs_python_crlf = False
        self.signatures = {}

    def load(self, path):
        require(path.is_relative_to(self.entry.parent), "import outside entry directory")
        require(path not in self.active, f"recursive import of {path.name}")
        if path in self.modules:
            return self.modules[path], []
        language = LANG.get(path.suffix)
        require(
            language in ("python", "javascript", "typescript")
            and (language == "python") == self.python,
            f"unsupported module {path}",
        )
        self.active.add(path)
        root = parser(language).parse(path.read_bytes()).root_node
        require(not root.has_error, f"syntax error in {path}")
        scope = {}
        statements = []
        for node in children(root):
            exported = node.type == "export_statement"
            if exported:
                node = field(node, "declaration") or node
            if node.type in ("import_statement", "import_from_statement"):
                self.include(node, path, scope)
            elif node.type in ("function_definition", "function_declaration"):
                name = identifier(field(node, "name"))
                params = []
                for param in children(field(node, "parameters")):
                    if param.type in ("typed_parameter", "required_parameter") and not field(
                        param, "value"
                    ):
                        param = children(param)[0]
                    params.append(identifier(param))
                require(len(params) == len(set(params)), "duplicate parameter")
                require(
                    name not in scope and not text(node).startswith("async "),
                    "unsupported declaration",
                )
                scope[name] = Function(scope, params, field(node, "body"), exported or self.python)
            elif (
                path == self.entry
                and self.python
                and node.type == "if_statement"
                and not field(node, "alternative")
                and re.fullmatch(
                    r"""__name__\s*==\s*(['"])__main__\1""", text(field(node, "condition"))
                )
            ):
                statements.extend(children(field(node, "consequence")))
            elif path == self.entry:
                statements.append(node)
            else:
                reject(node)
        self.active.remove(path)
        self.modules[path] = scope
        return scope, statements

    def include(self, node, path, scope):
        if self.python:
            if text(node) == "import sys":
                scope["sys"] = "sys"
                return
            module = field(node, "module_name")
            if not module or not re.fullmatch(r"\w+", text(module)):
                reject(node)
            filename = text(module) + ".py"
            names = children(node)[1:]
        else:
            filename = literal(field(node, "source"))
            clause = children(node)[0]
            if clause.type != "import_clause" or len(children(clause)) != 1:
                reject(node)
            group = children(clause)[0]
            if group.type != "named_imports":
                reject(node)
            names = children(group)
            if filename in ("fs", "node:fs") and text(group).replace(" ", "") == "{readFileSync}":
                scope["readFileSync"] = "fs"
                return
            require(filename.startswith("./"), "expected relative import")
        source, _ = self.load((path.parent / filename).resolve())
        for item in names:
            name = text(field(item, "name") or item)
            alias = text(field(item, "alias")) or name
            function = source.get(name)
            require(
                isinstance(function, Function) and function.exported and alias not in scope,
                f"unknown or duplicate function {name}",
            )
            scope[alias] = function

    def invoke(self, function, args):
        require(len(args) == len(function.parameters), "wrong argument count")
        key = (id(function), tuple(kind for _, kind in args))
        if key not in self.signatures:
            require(id(function) not in self.active, "recursive function")
            self.active.add(id(function))
            body = Emitter(self, function.module, dict(zip(function.parameters, key[1])))
            lines = body.statements(children(function.body))
            require(body.result, "missing return")
            name = f"helper{len(self.definitions)}"
            params = ", ".join(f"v_{p}: {kind}" for p, kind in body.parameters.items())
            self.definitions.append(f"priv fn {name}({params}) -> {body.result} " + block(lines))
            self.signatures[key] = name, body.result
            self.active.remove(id(function))
        name, kind = self.signatures[key]
        return name + "(" + ", ".join(code for code, _ in args) + ")", kind

    def width(self, value):
        self.needs_width = True
        return f"units({value})", "i64"

    def translate(self):
        scope, statements = self.load(self.entry)
        main = Emitter(self, scope)
        lines = main.statements(statements)
        if not lines or not lines[-1].startswith("return "):
            lines.append("0")
        if self.needs_width:
            step = "1" if self.python else "if point > 65535 { 2 } else { 1 }"
            self.definitions.append(
                "priv fn units(value: str) -> i64 "
                + block(
                    [
                        "let size: i64 = 0",
                        f"for point in value.chars() {{ size += {step} }}",
                        "size",
                    ]
                )
            )
        if self.needs_python_crlf:
            self.definitions.append("""priv fn python_crlf(value: [u8]) -> std.bytes.Bytes {
    let out = std.bytes.Bytes.with_capacity(value.len())
    for i in 0u64..value.len() {
        if value[i] == 10u8 { out.push_byte(13u8) }
        out.push_byte(value[i])
    }
    out
}""")
        signature = "pub fn main() -> u8"
        if main.services:
            signature += " needs { " + ", ".join(sorted(main.services)) + " }"
        if main.errors:
            signature += " fails { " + ", ".join(sorted(main.errors)) + " }"
        return "\n\n".join([*self.definitions, signature + " " + block(lines)]) + "\n"


class Emitter:
    def __init__(self, program, module, parameters=None):
        self.program = program
        self.module = module
        self.entry = parameters is None
        self.parameters = parameters or {}
        self.locals = self.parameters.copy()
        self.result = None
        self.services = set()
        self.errors = set()

    def argument(self, node):
        self.services.add("std.sys.Env")
        base = field(node, "value") if self.program.python else field(node, "object")
        key = field(node, "subscript") or field(node, "index")
        if not self.entry or not text(key).isdigit():
            reject(node)
        if self.program.python:
            require(text(base) == "sys.argv" and "sys" in self.module, "expected sys.argv")
            offset = 1
        else:
            require(text(base) == "process.argv", "expected process.argv")
            offset = 2
        index = int(text(key)) - offset
        require(index >= 0, "program name is not portable")
        return index

    def expr(self, node):
        kind = node.type
        raw = text(node)
        parts = children(node)
        if kind == "parenthesized_expression":
            return self.expr(parts[0])
        if kind == "string":
            return quoted(literal(node)), "str"
        if kind in ("integer", "number") and raw.isdigit():
            return f"{int(raw)}i64", "i64"
        if kind in ("true", "false"):
            return raw.lower(), "bool"
        if kind == "identifier" and raw in self.locals:
            return "v_" + raw, self.locals[raw]
        if kind in ("subscript", "subscript_expression"):
            return f"(std.sys.Env.arg({self.argument(node)}) ?? {{ return 2 }})", "str"
        if kind == "member_expression" and text(field(node, "property")) == "length":
            if raw == "process.argv.length" and self.entry:
                self.services.add("std.sys.Env")
                return "(std.os.args().len().to_i64() + 2)", "i64"
            return self.program.width(self.expr(parts[0])[0])
        if kind in (
            "binary_expression",
            "comparison_operator",
            "binary_operator",
            "boolean_operator",
        ):
            if len(parts) != 2:
                reject(node)
            left, right = parts
            op = (
                node.text[left.end_byte - node.start_byte : right.start_byte - node.start_byte]
                .strip()
                .decode()
            )
            if (
                op in ("??", "||")
                and left.type == "subscript_expression"
                and right.type == "string"
            ):
                index = self.argument(left)
                fallback = quoted(literal(right))
                if op == "||":
                    return (
                        f'{{ let arg = std.sys.Env.arg({index}) ?? ""\n'
                        f'if arg == "" {{ {fallback} }} else {{ arg }} }}',
                        "str",
                    )
                return f"(std.sys.Env.arg({index}) ?? {fallback})", "str"
            op = {"===": "==", "!==": "!=", "and": "&&", "or": "||"}.get(op, op)
            return binary(op, self.expr(left), self.expr(right))
        if kind in ("conditional_expression", "ternary_expression"):
            a, cond, b = parts if self.program.python else [parts[1], parts[0], parts[2]]
            yes, ty = self.expr(a)
            no, other = self.expr(b)
            require(ty == other, "inconsistent conditional")
            return f"if {self.expr(cond)[0]} {{ {yes} }} else {{ {no} }}", ty
        if kind in ("unary_expression", "unary_operator") and raw.startswith("-"):
            return f"(-{self.expr(parts[0])[0]})", "i64"
        if kind in ("call", "call_expression"):
            return self.call(node)
        reject(node)

    def call(self, node):
        name = text(field(node, "function"))
        args = children(field(node, "arguments"))
        if name in self.locals:
            reject(node)
        if isinstance(self.module.get(name), Function):
            return self.program.invoke(self.module[name], [self.expr(a) for a in args])
        if self.program.python and name == "len" and len(args) == 1:
            if self.entry and "sys" in self.module and text(args[0]) == "sys.argv":
                self.services.add("std.sys.Env")
                return "(std.os.args().len().to_i64() + 1)", "i64"
            return self.program.width(self.expr(args[0])[0])
        if self.entry:
            if name == ("int" if self.program.python else "Number") and len(args) == 1:
                self.errors.update(["std.Malformed", "std.Overflow"])
                return f"std.num.parse_i64({self.expr(args[0])[0]}.trim())?", "i64"
            if (name == "sys.stdin.read" and not args and "sys" in self.module) or (
                name == "readFileSync"
                and "readFileSync" in self.module
                and len(args) == 2
                and text(args[0]) == "0"
                and literal(args[1]) == "utf8"
            ):
                self.services.add("std.sys.Stdio")
                self.errors.update(["std.sys.IoError", "std.Malformed"])
                return "std.sys.Stdio.read_all_bytes(std.u64.MAX)?.to_str()?", "str"
        reject(node)

    def effect(self, node):
        name = text(field(node, "function"))
        args = children(field(node, "arguments"))
        if not self.entry or name in self.module or name in self.locals:
            reject(node)
        if self.program.python:
            if name.startswith("sys.") and "sys" not in self.module:
                reject(node)
            if (
                name == "print"
                and "sys" in self.module
                and len(args) == 2
                and text(args[1]).replace(" ", "") == "file=sys.stderr"
            ):
                args.pop()
                name = "print_err"
            outputs = {"print", "print_err", "sys.stdout.write", "sys.stderr.write"}
        else:
            outputs = {
                "console.log",
                "console.error",
                "process.stdout.write",
                "process.stderr.write",
            }
        if len(args) != 1:
            reject(node)
        if name == ("sys.exit" if self.program.python else "process.exit"):
            code = text(args[0])
            require(code.isdigit() and int(code) < 256, "expected constant exit status")
            return "return " + code
        if name not in outputs:
            reject(node)
        code, kind = self.expr(args[0])
        if name.endswith(".write"):
            require(kind == "str", "write expects text")
        else:
            if kind == "bool" and self.program.python:
                code = f'if {code} {{ "True" }} else {{ "False" }}'
            code = '"$' + "{" + code + r'}\n"'
        method = (
            "write_err_bytes"
            if name in ("print_err", "console.error") or "stderr" in name
            else "write_out"
        )
        # Python's text streams translate every LF on Windows, even LF in
        # a write() argument. Blood's Stdio writes bytes without translation.
        if self.program.python and os.linesep == "\r\n":
            self.program.needs_python_crlf = True
            code = f"python_crlf({code})"
        self.services.add("std.sys.Stdio")
        self.errors.add("std.sys.IoError")
        return f"std.sys.Stdio.{method}({code})?"

    def nested(self, node):
        previous = self.locals.copy()
        parts = (
            children(node) if node.type in ("block", "statement_block", "else_clause") else [node]
        )
        result = block(self.statements(parts))
        self.locals = previous
        return result

    def statements(self, nodes):
        return [self.statement(n) for n in nodes]

    def statement(self, node):
        parts = children(node)
        kind = node.type
        if (
            kind in ("expression_statement", "lexical_declaration", "variable_declaration")
            and len(parts) == 1
        ):
            return self.statement(parts[0])
        if kind in ("call", "call_expression"):
            return self.effect(node)
        if kind == "return_statement" and not self.entry and len(parts) == 1:
            code, ty = self.expr(parts[0])
            require(self.result in (None, ty), "inconsistent return types")
            self.result = ty
            return "return " + code + (".clone()" if ty == "str" else "")
        if kind in (
            "variable_declarator",
            "assignment",
            "assignment_expression",
            "augmented_assignment",
            "augmented_assignment_expression",
        ):
            name = identifier(field(node, "name") or field(node, "left"))
            rhs = field(node, "value") or field(node, "right")
            if (
                not rhs
                or name in self.module
                or name in self.parameters
                or name in ("process", "console")
            ):
                reject(node)
            code, ty = self.expr(rhs)
            if ty == "str":
                code = f"({code}).clone()"
            if name not in self.locals:
                if kind not in ("variable_declarator", "assignment"):
                    reject(node)
                self.locals[name] = ty
                return f"let v_{name}: {ty} = {code}"
            op = text(field(node, "operator")) or "="
            require(
                kind != "variable_declarator"
                and op in ("=", "+=", "-=", "*=")
                and ty == self.locals[name],
                "unsupported reassignment",
            )
            return f"v_{name} {op} {code}"
        if kind == "if_statement":
            condition = self.expr(field(node, "condition"))[0]
            code = f"if {condition} " + self.nested(field(node, "consequence"))
            other = field(node, "alternative")
            if other:
                if other.type != "else_clause":
                    reject(node)
                code += " else " + self.nested(children(other)[0])
            return code
        if kind == "while_statement" and not field(node, "alternative"):
            return f"while {self.expr(field(node, 'condition'))[0]} " + self.nested(
                field(node, "body")
            )
        if kind == "for_statement" and not field(node, "alternative"):
            previous = self.locals.copy()
            if self.program.python:
                name = identifier(field(node, "left"))
                iterable = field(node, "right")
                if text(field(iterable, "function")) != "range" or name in previous:
                    reject(node)
                bounds = children(field(iterable, "arguments"))
                require(len(bounds) == 1, "expected range(stop)")
                limit = self.expr(bounds[0])[0]
                init = f"let bound_{name}: i64 = {limit}\nlet v_{name}: i64 = 0"
                self.locals[name] = "i64"
                condition = f"v_{name} < bound_{name}"
            else:
                start = field(node, "initializer")
                if not start or start.type != "lexical_declaration":
                    reject(node)
                init = self.statement(start)
                name = identifier(field(children(start)[0], "name"))
                condition = self.expr(field(node, "condition"))[0]
                require(text(field(node, "increment")) == name + "++", "expected increment")
            body = self.nested(field(node, "body"))
            self.locals = previous
            return block([init, f"while {condition} " + block([body, f"v_{name} += 1"])])
        reject(node)
