"""Replay the scalar comparisons emitted by translate.verify as native Blood tests."""

from dataclasses import dataclass
import re
import subprocess
import tempfile
from pathlib import Path

from ba import digest, read, require


@dataclass
class Suite:
    namespace: str
    functions: dict
    rows: list


# Only consume the generated main, never examples or assertions in the source module.
SAMPLE = re.compile(
    r"assert_eq!\(original::((?:\w+::)*)(\w+)\(([^()]*)\)((?:\.to_bits\(\))?), "
    r'bindings::\2\(\3\).unwrap\(\)\4, "\2 sample (\d+)"\);'
)


def rust_samples(root, functions):
    code = (root / "verify.rs").read_text(encoding="utf-8")
    header, sep, main = code.rpartition("\nfn main(){\n")
    require(sep and "mod bindings;\nmod original {" in header, "missing generated verifier")
    rows = []
    prefixes = set()
    for line in main.splitlines():
        if not line.startswith("assert_eq!(original::"):
            continue
        sample = SAMPLE.fullmatch(line)
        require(sample, "unrecognized verifier sample")
        prefix, name, args, suffix, index = sample.groups()
        fn = functions[name]
        require(bool(suffix) == fn["result"].startswith("f"), "wrong result comparison")
        values = args.split(", ") if args else []
        require(len(values) == len(fn["args"]), "wrong sample arity")
        rows.append(dict(function=name, args=values, origin="recorded"))
        prefixes.add(prefix)
    require(rows and len(prefixes) == 1, "missing or inconsistent samples")
    return header.replace("mod bindings;\n", "", 1), prefixes.pop(), rows


def compile_oracle(stage, header, prefix, rows, functions, metadata, source):
    compiler = ["rustc"]
    edition = metadata.get("edition") or "2024"
    if metadata.get("parser") == "rustc_driver":
        require(
            source and digest(source.read_bytes()) == metadata["source_sha256"],
            "supply the original --source for a typed port",
        )
        compiler = ["rustup", "run", metadata["toolchain"], "rustc"]
        library = stage / "libba_input.rlib"
        run(
            [
                *compiler,
                "--edition",
                edition,
                "--crate-name",
                "ba_input",
                "--crate-type",
                "rlib",
                "-C",
                "overflow-checks=yes",
                source.resolve(),
                "-o",
                library,
            ],
            stage,
        )
        compiler += ["--extern", f"ba_input={library}"]

    # Rust prints integers only, including bit patterns for floating inputs/results.
    code = [header, "fn main() {"]
    for row in rows:
        name = row["function"]
        fn = functions[name]
        args = row["args"]
        expressions = []
        for value, ty in zip(args, fn["args"].values()):
            expressions.append(f"({value}).to_bits()" if ty.startswith("f") else value)
        call = f"original::{prefix}{name}({', '.join(args)})"
        expressions.append(call + (".to_bits()" if fn["result"].startswith("f") else ""))
        fmt = " ".join(["{}"] * len(expressions))
        code.append(f'println!("{fmt}", {", ".join(expressions)});')
    (stage / "oracle.rs").write_text("\n".join(code + ["}"]), encoding="utf-8")
    binary = stage / "oracle"
    run(
        [*compiler, "--edition", edition, "-C", "overflow-checks=yes", "oracle.rs", "-o", binary],
        stage,
    )
    output = run([binary], stage)
    require(output == run([binary], stage), "unstable Rust oracle")
    lines = output.splitlines()
    require(len(lines) == len(rows), "unexpected output from Rust oracle")
    for line, row in zip(lines, rows):
        *args, result = map(int, line.split())
        require(len(args) == len(row["args"]), "incorrect oracle response")
        row.update(args=args, expected=result)


def run(command, cwd):
    proc = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=120)
    require(proc.returncode == 0, f"Rust oracle failed: {proc.stderr[-2000:]}")
    return proc.stdout


def suite_for(root, options):
    if not (root / "verify.rs").exists():
        require(not options.source, "expected a translated package")
        return None
    bridge_info = read(root / "bridge.json")
    functions = bridge_info["functions"]
    metadata = read(root / "translation.json") if (root / "translation.json").exists() else {}
    header, prefix, rows = rust_samples(root, functions)
    require(len(rows) == metadata.get("verified_samples", len(rows)), "missing verifier samples")
    with tempfile.TemporaryDirectory() as tmp:
        compile_oracle(Path(tmp), header, prefix, rows, functions, metadata, options.source)
    return Suite(bridge_info["namespace"], functions, rows)


def literal(n, ty):
    if ty.startswith("f"):
        return f"{ty}.from_bits({n}u{ty[1:]})"
    if ty.startswith("i") and n == -(1 << (int(ty[1:]) - 1)):
        return f"std.{ty}.MIN"
    return f"{n}{ty}"


def assertions(suite, corrupt=False):
    tests = [f"namespace {suite.namespace}", 'test "ba_replay" {']
    for index, row in enumerate(suite.rows):
        name = row["function"]
        fn = suite.functions[name]
        args = ", ".join(literal(n, ty) for n, ty in zip(row["args"], fn["args"].values()))
        call = f"{name}({args})"
        ty = fn["result"]
        if ty.startswith("f"):
            call += ".to_bits()"
            ty = "u" + ty[1:]
        value = row["expected"]
        if corrupt and index == 0:
            value ^= 1
        assertion = f"assert {call} == {literal(value, ty)}"
        if fn.get("needs"):
            assertion = "provide { BaFfi } { " + assertion + " }"
        tests.append("    " + assertion)
    return "\n".join(tests + ["}", ""])
