"""Translate Rust to Blood with optional native differential verification."""

import argparse
import json
from pathlib import Path
import random
import re
import subprocess
import sys
import tempfile
import bridge
from ba import require

TOKEN = re.compile(r"\s*(==|!=|<=|>=|&&|\|\||[a-zA-Z_]\w*|\d+(?:\.\d+)?|[-+*/%<>(){},;=:])")
OPS = {
    op: n
    for n, group in enumerate(["||", "&&", "== != < <= > >=", "+ -", "* / %"], 1)
    for op in group.split()
}


class Parser:
    def __init__(self, text, functions):
        self.text = text
        self.functions = functions
        self.tokens = []
        self.i = 0
        self.called = set()
        pos = 0
        while pos < len(text):
            m = TOKEN.match(text, pos)
            require(m, f"unsupported Rust syntax at {text[pos : pos + 30]!r}")
            self.tokens.append(m[1])
            pos = m.end()
        self.tokens.append("EOF!")

    def peek(self):
        return self.tokens[self.i]

    def take(self, expected=None):
        token = self.peek()
        require(
            token != "EOF!" and (expected is None or token == expected),
            f"expected {expected or 'expression'}, found {token}",
        )
        self.i += 1
        return token

    def expr(self, prec=1):
        token = self.take()
        if token == "if":
            cond = self.expr()
            yes = self.block()
            self.take("else")
            no = self.expr(6) if self.peek() == "if" else self.block()
            left = f"if {cond} {yes} else {no}"
        elif token == "(":
            left = "(" + self.expr() + ")"
            self.take(")")
        elif token == "-":
            left = "(-" + self.expr(6) + ")"
        elif self.peek() == "(" and token in self.functions:
            self.called.add(token)
            self.take("(")
            args = []
            while self.peek() != ")":
                args.append(self.expr())
                if self.peek() == ")":
                    break
                self.take(",")
            self.take(")")
            require(
                len(args) == len(self.functions[token]["args"]),
                f"wrong argument count for {token}",
            )
            left = f"{token}({', '.join(args)})"
        else:
            require(
                token in self.local or re.fullmatch(r"\d+(?:\.\d+)?", token),
                f"unsupported expression {token}",
            )
            left = token
        while OPS.get(self.peek(), 0) >= prec:
            op = self.take()
            right = self.expr(OPS[op] + 1)
            left = f"({left} {op} {right})"
        return left

    def block(self):
        self.take("{")
        parent = self.local.copy()
        lines = []
        while self.peek() == "let":
            self.take()
            name = self.take()
            require(
                re.fullmatch(bridge.ID, name) and name not in self.local and name != "mut",
                "expected fresh immutable binding",
            )
            decl = name
            if self.peek() == ":":
                self.take()
                ty = self.take()
                require(ty in bridge.NUM, "unsupported local type")
                decl += ": " + ty
            self.take("=")
            lines.append("let " + decl + " = " + self.expr())
            self.take(";")
            self.local.add(name)
        ret = self.peek() == "return"
        if ret:
            self.take()
        lines.append(self.expr())
        if ret and self.peek() == ";":
            self.take()
        self.take("}")
        self.local = parent
        return "{\n" + "\n".join("    " + s.replace("\n", "\n    ") for s in lines) + "\n}"


def translate(text, functions):
    source = re.sub(r"//[^\n]*", "", text).strip()
    require(
        all(t in bridge.NUM for f in functions.values() for t in f["args"].values()),
        "numeric arguments only",
    )
    output = ["namespace baport"]
    pos = 0
    graph = {}
    for name, f in functions.items():
        head = bridge.HEAD.match(source, pos)
        require(head and head[1] == name, "expected only standalone pub fn definitions")
        start = head.end() - 1
        depth = 0
        for i in range(start, len(source)):
            depth += (source[i] == "{") - (source[i] == "}")
            if depth == 0:
                break
        require(depth == 0, "unclosed function")
        parser = Parser(source[start : i + 1], functions)
        parser.local = set(f["args"])
        output.append(bridge.declaration(name, f).split("{")[0] + parser.block())
        graph[name] = parser.called
        pos = i + 1
        while pos < len(source) and source[pos].isspace():
            pos += 1
    require(not source[pos:].strip(), "unexpected Rust items")
    while graph:
        ready = [n for n, edges in graph.items() if not edges.intersection(graph)]
        require(ready, "recursive calls unsupported")
        for n in ready:
            del graph[n]
    return "\n\n".join(output) + "\n"


def verify(
    pkg,
    source,
    functions,
    count,
    seed,
    prefix="",
    bench=False,
    edges=False,
    workspace=False,
    edition="2024",
    compiler=("rustc",),
):
    bridge.build(pkg)
    rng = random.Random(seed)
    vectors = {name: [] for name in functions}
    code = ["mod bindings;", "mod original {\n" + source + "\n}", "fn main(){"]
    if workspace:
        code.insert(0, "pub use original::*;")
    for name, f in functions.items():
        suffix = ".to_bits()" if f["result"].startswith("f") else ""
        for i in range(count):
            values = []
            for ty in f["args"].values():
                n = [0, 1, -1, 2][i] if i < 4 else rng.randint(-10, 10)
                if ty.startswith("u"):
                    n = abs(n)
                edge = [f"{ty}::MIN", f"{ty}::MAX"]
                if ty.startswith("f"):
                    edge += [
                        f"-0.0{ty}",
                        f"{ty}::MIN_POSITIVE",
                        f"0.5{ty}",
                        f"{ty}::INFINITY",
                        f"{ty}::NEG_INFINITY",
                    ]
                values.append(edge[i] if edges and i < len(edge) else str(n) + ty)
            args = ", ".join(values)
            vectors[name].append(args)
            code.append(
                f'assert_eq!(original::{prefix}{name}({args}){suffix}, bindings::{name}({args}).unwrap(){suffix}, "{name} sample {i}");'
            )
        if name in json.loads((pkg / "bridge.json").read_text()).get("batch", []):
            code.append(f"""let src=[{",".join(vectors[name])}];
let mut dst=[{0}{f["result"]};{count}];
bindings::{name}_batch(&src,&mut dst).unwrap();
for i in 0..src.len() {{assert_eq!(original::{prefix}{name}(src[i]){suffix},dst[i]{suffix});}}
assert!(bindings::{name}_batch(&src,&mut []).is_err());
bindings::{name}_batch(&[],&mut []).unwrap();""")
    code.append("}")
    (pkg / "verify.rs").write_text("\n".join(code) + "\n")
    with tempfile.TemporaryDirectory() as tmp:
        binary = str(Path(tmp) / ("verify.exe" if sys.platform == "win32" else "verify"))
        subprocess.run(
            [
                *compiler,
                "--edition",
                edition,
                "-C",
                "overflow-checks=yes",
                "verify.rs",
                "-L",
                ".",
                "-o",
                binary,
            ],
            cwd=pkg,
            check=True,
            timeout=120,
        )
        subprocess.run([binary], cwd=pkg, check=True, timeout=30, env=bridge.native_host_env(pkg))
    if bench:
        from performance import measure

        measure(pkg, source, functions, prefix, vectors, workspace, edition, compiler)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("target", type=Path)
    p.add_argument("--edges", action="store_true")
    p.add_argument("--batch", action="store_true")
    p.add_argument("--verify", action="store_true")
    p.add_argument(
        "--implementation",
        type=Path,
        help="verify an existing Blood proposal against a plain Rust interface",
    )
    p.add_argument("--bench", action="store_true", help="verify and benchmark each export")
    p.add_argument(
        "--ast",
        action="store_true",
        help="translate numeric Rust modules using Tree-sitter",
    )
    p.add_argument("--count", type=int, default=32)
    p.add_argument(
        "--rustc", action="store_true", help="translate a trusted crate using typed, expanded HIR"
    )
    p.add_argument(
        "--mir-fallback", action="store_true",
        help="with --rustc, lower remaining bodies using Blood arena values and explicit host services",
    )
    p.add_argument(
        "--workspace", action="store_true",
        help="with --rustc, link Cargo workspace libraries and binaries into one Blood package",
    )
    p.add_argument(
        "--edition", choices=("2018", "2021", "2024"), default="2024",
        help="edition for standalone --rustc input",
    )
    p.add_argument("--seed", type=int, default=42)
    a = p.parse_args()
    a.verify = a.verify or a.bench or a.edges
    try:
        require(not a.target.exists() and not a.target.is_symlink(), "target exists")
        require(not a.workspace or a.rustc, "--workspace requires --rustc")
        require(not a.mir_fallback or a.rustc, "--mir-fallback requires --rustc")
        require(not a.mir_fallback or not a.workspace, "--mir-fallback requires a single crate")
        if a.rustc:
            import typed

            return typed.translate(a, verify)
        require(
            a.source.suffix == ".rs" and a.source.stat().st_size <= 1024**2,
            "expected Rust source up to 1 MiB",
        )
        text = a.source.read_text(encoding="utf-8")
        prefix = ""
        if a.implementation:
            require(not a.ast, "choose either --implementation or --ast")
            a.verify = True
            functions = bridge.signatures(text, True)
            port = a.implementation.read_text(encoding="utf-8")
            require(
                port.splitlines() and port.splitlines()[0].strip() == "namespace baport",
                "expected namespace baport",
            )
            require(bridge.signatures(port, False) == functions, "proposal signature drift")
        elif a.ast:
            from rust_ast import Module

            module = Module(text)
            functions, port, prefix = module.exports, module.code(), module.path
        else:
            functions = bridge.signatures(text, True)
            port = translate(text, functions)
        require(
            1 <= a.count <= 1000 and a.count * len(functions) <= 5000,
            "invalid verification size",
        )
        with tempfile.TemporaryDirectory(dir=a.target.parent) as temp:
            pkg = Path(temp) / "port"
            info = bridge.generate(a.source, pkg, interface=functions, batch=a.batch or a.bench)
            (pkg / "port.blood").write_text(port)
            if a.verify:
                verify(pkg, text, functions, a.count, a.seed, prefix, a.bench, a.edges)
            info.update(
                directory=str(a.target),
                needs_port=False,
                module=prefix,
                parser="proposal" if a.implementation else "tree-sitter" if a.ast else "builtin",
                verified_samples=a.count * len(functions) if a.verify else 0,
                edges=a.edges,
                seed=a.seed,
            )
            (pkg / "translation.json").write_text(json.dumps(info, indent=2) + "\n")
            pkg.rename(a.target)
        print(json.dumps(info))
    except (ValueError, OSError, RecursionError, subprocess.SubprocessError) as e:
        p.error(str(e))


if __name__ == "__main__":
    main()
