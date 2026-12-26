#!/usr/bin/env python3
"""Differentially validate log::__private_api::enabled on a translated log port."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

MAIN = r'''
use log::{Level, Log, Metadata, Record, RecordBuilder};

struct Tape;
impl Log for Tape {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info && metadata.target().len() != 4
    }
    fn log(&self, _record: &Record<'_>) {}
    fn flush(&self) {}
}

fn main() {
    let new_record = RecordBuilder::new().build();
    println!(
        "new|{}|{}|{}|{}|{}",
        new_record.level(),
        new_record.target(),
        new_record.module_path().unwrap_or(""),
        new_record.file().unwrap_or(""),
        new_record.line().unwrap_or(0)
    );
    let default_record = RecordBuilder::default().build();
    println!(
        "default|{}|{}|{}|{}|{}",
        default_record.level(),
        default_record.target(),
        default_record.module_path().unwrap_or(""),
        default_record.file().unwrap_or(""),
        default_record.line().unwrap_or(0)
    );
    let mut builder = Record::builder();
    builder
        .level(Level::Warn)
        .target("hité🦀")
        .module_path(Some("probe::path"))
        .file(Some("probe.rs"))
        .line(Some(42));
    let record = builder.build();
    println!(
        "record|{}|{}|{}|{}|{}",
        record.level(),
        record.target(),
        record.module_path().unwrap_or(""),
        record.file().unwrap_or(""),
        record.line().unwrap_or(0)
    );
    for (level, target) in [
        (Level::Warn, "hit"),
        (Level::Info, "hit"),
        (Level::Debug, "hit"),
        (Level::Warn, "miss"),
        (Level::Warn, "hité🦀"),
    ] {
        println!("{}", log::__private_api::enabled(Tape, level, target));
    }
}
'''

LEVELS = [".Warn", ".Info", ".Debug", ".Warn", ".Warn"]
TARGETS = ["hit", "hit", "hit", "miss", "hité🦀"]


def blood_string(text: str) -> str:
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'


def behavior(results: list[bool], record: list[str]) -> str:
    lines = [
        "namespace baport",
        "",
        "struct Tape { marker: u64 }",
        "impl BaTrait_Log for Tape {",
        "    fn enabled(arg0: Self, arg1: Metadata) -> bool {",
        "        (match arg1.level { .Error => true, .Warn => true, .Info => true, _ => false }) && arg1.target.len() != 4",
        "    }",
        "    fn flush(arg0: Self) -> () { () }",
        "}",
        "",
        'test "enabled builder chain and record build match Rust" {',
        "    let new_builder = RecordBuilder__a__new()",
        "    let new_record = RecordBuilder__a__build(new_builder)",
        "    assert match new_record.metadata.level { .Info => true, _ => false }",
        "    assert new_record.metadata.target == \"\"",
        "    assert match new_record.module_path { .None => true, _ => false }",
        "    assert match new_record.file { .None => true, _ => false }",
        "    assert match new_record.line { .None => true, _ => false }",
        "    let default_builder = RecordBuilder_____default()",
        "    let default_record = RecordBuilder__a__build(default_builder)",
        "    assert match default_record.metadata.level { .Info => true, _ => false }",
        "    assert default_record.metadata.target == \"\"",
        "    let rb = Record__a__builder()",
        "    let loan = RecordBuilder__a__level(mut rb, .Warn)",
        "    assert loan.len() == 1",
        "    let loan = RecordBuilder__a__target(mut rb, \"hité🦀\")",
        "    assert loan.len() == 1",
        "    let loan = RecordBuilder__a__module_path(mut rb, .Some(\"probe::path\"))",
        "    assert loan.len() == 1",
        "    let loan = RecordBuilder__a__file(mut rb, .Some(\"probe.rs\"))",
        "    assert loan.len() == 1",
        "    let loan = RecordBuilder__a__line(mut rb, .Some(42u32))",
        "    assert loan.len() == 1",
        "    let built = RecordBuilder__a__build(rb)",
        "    assert match built.metadata.level { .Warn => true, _ => false }",
        "    assert built.metadata.target == \"hité🦀\"",
        "    assert match built.line { .Some(42u32) => true, _ => false }",
    ]
    for result, level, target in zip(results, LEVELS, TARGETS):
        call = f"enabled<Tape>(Tape {{ marker: 0 }}, {level}, {blood_string(target)})"
        lines.append(f"    assert {call}" if result else f"    assert !{call}")
    lines.append("}")
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("log_src", type=Path, help="pinned log crate checkout")
    parser.add_argument("port", type=Path, help="translated log port")
    args = parser.parse_args()
    blood = shutil.which("blood")
    cargo = shutil.which("cargo")
    if not blood or not cargo:
        raise RuntimeError("requires blood and cargo in PATH")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        probe = work / "probe"
        (probe / "src").mkdir(parents=True)
        (probe / "Cargo.toml").write_text(
            '[package]\nname="log-enabled-oracle"\nversion="0.1.0"\nedition="2021"\n'
            '[dependencies]\nlog={path="%s"}\n' % args.log_src.resolve()
        )
        (probe / "src/main.rs").write_text(MAIN)
        run = subprocess.run(
            [cargo, "run", "--offline", "--quiet"],
            cwd=probe,
            check=True,
            text=True,
            capture_output=True,
        )
        lines_out = run.stdout.splitlines()
        if len(lines_out) != 8 or not lines_out[2].startswith("record|"):
            raise RuntimeError(f"expected 3 records plus 5 oracle results, got {len(lines_out)}")
        for index, prefix in enumerate(("new|", "default|")):
            if not lines_out[index].startswith(prefix):
                raise RuntimeError(f"missing {prefix} oracle: {lines_out[index]}")
            fields = lines_out[index].split("|")[1:]
            if fields != ["INFO", "", "", "", "0"]:
                raise RuntimeError(f"unexpected {prefix} oracle: {fields}")
        record = lines_out[2].split("|")[1:]
        if len(record) != 5:
            raise RuntimeError(f"bad record oracle: {lines_out[0]}")
        if record != ["WARN", "hité🦀", "probe::path", "probe.rs", "42"]:
            raise RuntimeError(f"unexpected record oracle: {record}")
        results = [line == "true" for line in lines_out[3:]]
        port_copy = work / "port"
        shutil.copytree(args.port, port_copy)
        (port_copy / "behavior.blood").write_text(behavior(results, record))
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "--db", work / "check.db"],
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
        if "executed=1 passed=1" not in test.stdout + test.stderr:
            print("expected executed=1 passed=1", file=sys.stderr)
            return 1
    print("log enabled and RecordBuilder constructors: Rust oracle and native Blood matched new/default/builder plus 5 level/target cases")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
