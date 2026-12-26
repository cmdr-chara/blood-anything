#!/usr/bin/env python3
"""Differentially validate the 15 regex builder setter bodies.

The input port must be a translation of the pinned regex crate. The script
builds a temporary Rust oracle against the same crate, extracts the observable
configuration values set by each public setter, generates a Blood behavior
using those oracle values, and runs it natively. The three private Builder
methods are exercised through all four public builder families that delegate
to them.
"""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

MAIN = r'''
macro_rules! report {
    ($label:literal, $make:expr) => {{
        let mut b = $make;
        b.line_terminator(0);
        println!(concat!($label, "_line0 {:?}"), b);
        let mut b = $make;
        b.line_terminator(u8::MAX);
        println!(concat!($label, "_linemax {:?}"), b);
        let mut b = $make;
        b.size_limit(0);
        println!(concat!($label, "_size0 {:?}"), b);
        let mut b = $make;
        b.size_limit(usize::MAX);
        println!(concat!($label, "_sizemax {:?}"), b);
        let mut b = $make;
        b.dfa_size_limit(0);
        println!(concat!($label, "_dfa0 {:?}"), b);
        let mut b = $make;
        b.dfa_size_limit(usize::MAX);
        println!(concat!($label, "_dfamax {:?}"), b);
        let mut b = $make;
        b.unicode(false);
        println!(concat!($label, "_unicodefalse {:?}"), b);
        let mut b = $make;
        b.unicode(true);
        println!(concat!($label, "_unicodetrue {:?}"), b);
    }};
}

fn main() {
    println!("string_regex_initial {:?}", regex::RegexBuilder::new("x"));
    println!("string_set_initial {:?}", regex::RegexSetBuilder::new(["x"]));
    println!("bytes_regex_initial {:?}", regex::bytes::RegexBuilder::new("x"));
    println!("bytes_set_initial {:?}", regex::bytes::RegexSetBuilder::new(["x"]));
    report!("string_regex", regex::RegexBuilder::new("x"));
    report!("string_set", regex::RegexSetBuilder::new(["x"]));
    report!("bytes_regex", regex::bytes::RegexBuilder::new("x"));
    report!("bytes_set", regex::bytes::RegexSetBuilder::new(["x"]));
}
'''


CASES = [
    ("string_regex", "string", "RegexBuilder", "RegexBuilderView"),
    ("string_set", "string", "RegexSetBuilder", "RegexSetBuilderView"),
    ("bytes_regex", "bytes", "RegexBuilder", "RegexBuilder_2View"),
    ("bytes_set", "bytes", "RegexSetBuilder", "RegexSetBuilder_2View"),
]


def oracle(regex_src: Path, work: Path) -> dict[str, dict[str, int]]:
    probe = work / "probe"
    (probe / "src").mkdir(parents=True)
    (probe / "Cargo.toml").write_text(
        '[package]\nname="regex-builder-oracle"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nregex={path="%s"}\n' % regex_src
    )
    (probe / "src/main.rs").write_text(MAIN)
    run = subprocess.run(
        ["cargo", "run", "--offline", "--quiet"],
        cwd=probe,
        check=True,
        text=True,
        capture_output=True,
    )
    lines = {}
    for line in run.stdout.splitlines():
        key, debug = line.split(" ", 1)
        lines[key] = debug
    if len(lines) != 36:
        raise RuntimeError(f"expected 36 oracle lines, got {len(lines)}")

    out = {}
    for prefix, _module, _rust_type, _view in CASES:
        values = {}
        for extreme in ("0", "max"):
            key = f"line{extreme}"
            terms = re.findall(
                r"line_terminator: (?:Some\()?([0-9]+)", lines[f"{prefix}_{key}"]
            )
            if len(terms) != 2:
                raise RuntimeError(f"bad line terminator oracle for {prefix}/{key}: {terms}")
            values[key + "_meta"] = int(terms[0])
            values[key + "_syntax"] = int(terms[1])
            for kind, pattern in (
                ("size", r"nfa_size_limit: Some\(Some\(([0-9]+)\)\)"),
                ("dfa", r"hybrid_cache_capacity: Some\(([0-9]+)\)"),
            ):
                found = re.search(pattern, lines[f"{prefix}_{kind}{extreme}"])
                if not found:
                    raise RuntimeError(f"missing {kind} oracle for {prefix}/{extreme}")
                values[f"{kind}{extreme}"] = int(found.group(1))
        for enabled in ("false", "true"):
            found = re.search(
                r"syntaxc: Config \{[^}]*?unicode: (true|false)",
                lines[f"{prefix}_unicode{enabled}"],
            )
            if not found:
                raise RuntimeError(f"missing unicode oracle for {prefix}/{enabled}")
            values["unicode" + enabled] = found.group(1) == "true"
        initial = lines[f"{prefix}_initial"]
        for key, pattern in (
            ("initial_nfa", r"nfa_size_limit: Some\(Some\(([0-9]+)\)\)"),
            ("initial_dfa", r"hybrid_cache_capacity: Some\(([0-9]+)\)"),
        ):
            found = re.search(pattern, initial)
            if not found:
                raise RuntimeError(f"missing initial {key} oracle for {prefix}")
            values[key] = int(found.group(1))
        found = re.search(r"syntaxc: Config \{[^}]*?unicode: (true|false)", initial)
        if not found:
            raise RuntimeError(f"missing initial unicode oracle for {prefix}")
        values["initial_unicode"] = found.group(1) == "true"
        out[prefix] = values
    return out


def behavior(values: dict[str, dict[str, int]]) -> str:
    chunks = [
        "namespace baport",
        "",
        "fn syntax_base() -> Ext_regex_automata__util__syntax__Config {",
        "    Ext_regex_automata__util__syntax__Config { case_insensitive: false, multi_line: false, dot_matches_new_line: false, crlf: false, line_terminator: 10u8, swap_greed: false, ignore_whitespace: false, unicode: true, utf8: true, nest_limit: 250u32, octal: false }",
        "}",
        "",
        "fn metac_base() -> Ext_regex_automata__meta__ConfigView {",
        "    Ext_regex_automata__meta__ConfigView { match_kind: .None, utf8_empty: .None, autopre: .None, which_captures: .None, nfa_size_limit: .Some(.Some(10485760u64)), onepass_size_limit: .None, hybrid_cache_capacity: .Some(2097152u64), hybrid: .None, dfa: .None, dfa_size_limit: .None, dfa_state_limit: .None, onepass: .None, backtrack: .None, byte_classes: .None, line_terminator: .None, pool_capacity: .None }",
        "}",
        "",
        "fn builder_base() -> BuilderView {",
        "    builders__Builder_default()",
        "}",
    ]
    for prefix, module, rust_type, view in CASES:
        v = values[prefix]
        chunks.extend(
            [
                "",
                f'test "{module} {rust_type} setters" {{',
                f"    let base = builder_base()",
                f"    assert base.metac.nfa_size_limit == .Some(.Some({v['initial_nfa']}u64))",
                f"    assert base.metac.hybrid_cache_capacity == .Some({v['initial_dfa']}u64)",
                f"    assert base.syntaxc.unicode == {str(v['initial_unicode']).lower()}",
                f"    let b = {view} {{ builder: base }}",
                f"    let loan = builders__{module}__{rust_type}_line_terminator(mut b, {v['line0_meta']}u8)",
                f"    assert loan.len() == 1 && b.builder.metac.line_terminator == .Some({v['line0_meta']}u8) && b.builder.syntaxc.line_terminator == {v['line0_syntax']}u8",
                f"    let loan = builders__{module}__{rust_type}_line_terminator(mut b, {v['linemax_meta']}u8)",
                f"    assert loan.len() == 1 && b.builder.metac.line_terminator == .Some({v['linemax_meta']}u8) && b.builder.syntaxc.line_terminator == {v['linemax_syntax']}u8",
                f"    let loan = builders__{module}__{rust_type}_size_limit(mut b, {v['size0']}u64)",
                f"    assert loan.len() == 1 && b.builder.metac.nfa_size_limit == .Some(.Some({v['size0']}u64))",
                f"    let loan = builders__{module}__{rust_type}_size_limit(mut b, {v['sizemax']}u64)",
                f"    assert loan.len() == 1 && b.builder.metac.nfa_size_limit == .Some(.Some({v['sizemax']}u64))",
                f"    let loan = builders__{module}__{rust_type}_dfa_size_limit(mut b, {v['dfa0']}u64)",
                f"    assert loan.len() == 1 && b.builder.metac.hybrid_cache_capacity == .Some({v['dfa0']}u64)",
                f"    let loan = builders__{module}__{rust_type}_dfa_size_limit(mut b, {v['dfamax']}u64)",
                f"    assert loan.len() == 1 && b.builder.metac.hybrid_cache_capacity == .Some({v['dfamax']}u64)",
                f"    let loan = builders__{module}__{rust_type}_unicode(mut b, false)",
                f"    assert loan.len() == 1 && b.builder.syntaxc.unicode == {str(v['unicodefalse']).lower()}",
                f"    let loan = builders__{module}__{rust_type}_unicode(mut b, true)",
                f"    assert loan.len() == 1 && b.builder.syntaxc.unicode == {str(v['unicodetrue']).lower()}",
                "}",
            ]
        )
    return "\n".join(chunks) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("regex_src", type=Path, help="pinned regex crate checkout")
    parser.add_argument("port", type=Path, help="translated regex port")
    args = parser.parse_args()
    blood = shutil.which("blood")
    cargo = shutil.which("cargo")
    if not blood or not cargo:
        raise RuntimeError("requires blood and cargo in PATH")

    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        values = oracle(args.regex_src.resolve(), work)
        port_copy = work / "port"
        shutil.copytree(args.port, port_copy)
        (port_copy / "behavior.blood").write_text(behavior(values))
        check_db = work / "check.db"
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "--db", check_db],
            cwd=port_copy,
            text=True,
            capture_output=True,
        )
        if check.returncode != 0:
            print(check.stdout + check.stderr, file=sys.stderr)
            return check.returncode
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        test = subprocess.run(
            [blood, "test", "--engine", "native", "--db", work / "native.db"],
            cwd=port_copy,
            env=env,
            text=True,
            capture_output=True,
        )
        print(test.stdout + test.stderr, end="")
        if test.returncode != 0:
            return test.returncode
        if "executed=4 passed=4" not in test.stdout + test.stderr:
            print("expected executed=4 passed=4", file=sys.stderr)
            return 1
    print("regex builder default plus setters: 4 private/shared bodies validated; 12 public setter bodies passed through all delegating families")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
