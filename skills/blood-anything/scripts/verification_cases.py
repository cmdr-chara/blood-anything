"""Replay the scalar comparisons emitted by translate.verify as native Blood tests."""

from dataclasses import dataclass
from itertools import product
import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from ba import digest, read, require


@dataclass
class Suite:
    namespace: str
    functions: dict
    rows: list
    contracts: dict | None = None
    reordered: list | None = None

    def shuffle(self, seed):
        self.reordered = list(self.rows)
        random.Random(seed).shuffle(self.reordered)
        if self.reordered == self.rows:
            self.reordered = self.rows[1:] + self.rows[:1]
        require(self.reordered != self.rows, "need distinct samples to reorder")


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
    binary = stage / ("oracle.exe" if sys.platform == "win32" else "oracle")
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


def in_range(value, ty):
    require(re.fullmatch("[iu](8|16|32|64)", ty), "expected an integer type")
    width = 1 << int(ty[1:])
    low = -width // 2 if ty.startswith("i") else 0
    return type(value) is int and low <= value < low + width


def thresholds(source):
    # Decimal constants on either side of a comparison in the reference code.
    number = r"(-?\d[\d_]*)(?:[iu](?:8|16|32|64))?\b"
    comparison = r"(?:<=|>=|==|!=|(?<!-)>(?!>)|<(?!<))"
    source = re.sub(r"//[^\n]*|/\*.*?\*/|\"(?:[^\"\\]|\\.)*\"", "", source, flags=re.S)
    values = re.findall(comparison + r"\s*" + number, source)
    values += re.findall(r"(?<!\w)" + number + r"\s*" + comparison, source)
    return {int(value.replace("_", "")) for value in values}


def extend(rows, functions, source, options):
    def append(name, values, origin):
        types = functions[name]["args"].values()
        require(
            len(values) == len(types) and all(in_range(v, ty) for v, ty in zip(values, types)),
            "invalid integer row",
        )
        require(len(rows) < 5000, "verification exceeds 5000 samples")
        args = [f"{v}{ty}" for v, ty in zip(values, types)]
        rows.append(dict(function=name, args=args, origin=origin))

    selected = {row["function"] for row in rows}
    if options.function:
        require(options.function in selected, "unknown sample function")
        selected = {options.function}
    if options.cases:
        cases = read(options.cases)
        require(isinstance(cases, list) and cases, "expected independent input rows")
        for case in cases:
            require(
                isinstance(case, dict)
                and set(case) == {"function", "args"}
                and case["function"] in selected
                and isinstance(case["args"], list),
                "expected independent function and args",
            )
            append(case["function"], case["args"], "independent")
    if options.exhaustive:
        lo, hi = options.exhaustive
        for name in sorted(selected):
            arity = len(functions[name]["args"])
            require(
                arity and 0 < hi - lo + 1 <= 5000 and (hi - lo + 1) ** arity <= 5000 - len(rows),
                "invalid or excessive exhaustive domain",
            )
            for values in product(range(lo, hi + 1), repeat=arity):
                append(name, values, "exhaustive")
    if options.boundaries or options.threshold:
        points = set(options.threshold)
        if options.boundaries:
            points.update(thresholds(source))
        before = len(rows)
        for name in sorted(selected):
            types = list(functions[name]["args"].values())
            if any(ty.startswith("f") for ty in types):
                continue
            for index, ty in enumerate(types):
                for value in sorted({point + d for point in points for d in (-1, 0, 1)}):
                    if in_range(value, ty):
                        values = [1] * len(types)
                        values[index] = value
                        append(name, values, "boundary")
        require(len(rows) > before, "no integer boundaries, supply --threshold N")


def suite_for(root, options):
    extra = (
        options.cases
        or options.function
        or options.exhaustive
        or options.boundaries
        or options.threshold
    )
    if options.spec:
        from verification_rules import frozen_suite

        require(not (extra or options.source), "frozen examples supply all inputs")
        return frozen_suite(options.spec)
    if not (root / "verify.rs").exists():
        require(
            not (options.source or extra or options.shuffle is not None or options.contracts),
            "expected a translated package",
        )
        return None
    bridge_info = read(root / "bridge.json")
    functions = bridge_info["functions"]
    metadata = read(root / "translation.json") if (root / "translation.json").exists() else {}
    header, prefix, rows = rust_samples(root, functions)
    require(len(rows) == metadata.get("verified_samples", len(rows)), "missing verifier samples")
    if extra:
        code = options.source.read_text(encoding="utf-8") if options.source else header
        extend(rows, functions, code, options)
    with tempfile.TemporaryDirectory() as tmp:
        compile_oracle(Path(tmp), header, prefix, rows, functions, metadata, options.source)
    seen = set()
    for row in rows:
        key = (row["function"], tuple(row["args"]))
        if row["origin"] == "independent":
            require(
                key not in seen, "independent inputs must be distinct and absent from the recording"
            )
        seen.add(key)
    return Suite(bridge_info["namespace"], functions, rows)


def literal(n, ty):
    if ty == "bool":
        return str(n).lower()
    if ty.startswith("f"):
        return f"{ty}.from_bits({n}u{ty[1:]})"
    if ty.startswith("i") and n == -(1 << (int(ty[1:]) - 1)):
        return f"std.{ty}.MIN"
    return f"{n}{ty}"


def assertions(suite, corrupt=False):
    tests = [f"namespace {suite.namespace}"]
    if suite.contracts:
        from verification_rules import wrappers

        tests.extend(wrappers(suite))
    tests.append('test "ba_replay" {')
    for index, row in enumerate(suite.rows + (suite.reordered or [])):
        name = row["function"]
        fn = suite.functions[name]
        args = ", ".join(literal(n, ty) for n, ty in zip(row["args"], fn["args"].values()))
        target = f"ba_checked_{name}" if suite.contracts and name in suite.contracts else name
        call = f"{target}({args})"
        ty = fn["result"]
        if ty.startswith("f"):
            call += ".to_bits()"
            ty = "u" + ty[1:]
        value = row["expected"]
        if corrupt and index == 0:
            value = not value if ty == "bool" else value ^ 1
        assertion = f"assert {call} == {literal(value, ty)}"
        if fn.get("needs"):
            assertion = "provide { BaFfi } { " + assertion + " }"
        tests.append("    " + assertion)
    return "\n".join(tests + ["}", ""])
