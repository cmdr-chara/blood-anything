#!/usr/bin/env python3
"""Differentially validate enabled, record builders, and reference log forwarding."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

MAIN = r'''
use log::{Level, Log, Metadata, Record};

struct Tape;
impl Log for Tape {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info && metadata.target().len() != 4
    }
    fn log(&self, record: &Record<'_>) {
        assert_eq!(record.level(), Level::Warn);
        assert_eq!(record.target(), "hité🦀");
        assert_eq!(record.module_path(), Some("server"));
        assert_eq!(record.file(), Some("app.rs"));
        assert_eq!(record.line(), Some(433));
    }
    fn flush(&self) {}
}

fn forward<T: ?Sized + Log>(logger: &T, record: &Record<'_>) {
    <&T as Log>::log(&logger, record)
}

fn main() {
    for (level, target) in [
        (Level::Warn, "hit"),
        (Level::Info, "hit"),
        (Level::Debug, "hit"),
        (Level::Warn, "miss"),
        (Level::Warn, "hité🦀"),
    ] {
        println!("{}", log::__private_api::enabled(Tape, level, target));
    }

    let default = log::Record::builder().build();
    println!(
        "default={}",
        default.level() == Level::Info
            && default.target().is_empty()
            && default.module_path().is_none()
            && default.file().is_none()
            && default.line().is_none()
            && default.args().to_string().is_empty()
    );

    let mut builder = log::Record::builder();
    builder
        .level(Level::Warn)
        .target("hité🦀")
        .module_path(Some("server"))
        .file(Some("app.rs"))
        .line(Some(433));
    let custom = builder.build();
    println!(
        "custom={}",
        custom.level() == Level::Warn
            && custom.target() == "hité🦀"
            && custom.module_path() == Some("server")
            && custom.file() == Some("app.rs")
            && custom.line() == Some(433)
            && custom.args().to_string().is_empty()
    );

    builder.level(Level::Info).target("next");
    let reused = builder.build();
    println!(
        "reused={}",
        reused.level() == Level::Info
            && reused.target() == "next"
            && custom.level() == Level::Warn
            && custom.target() == "hité🦀"
    );

    let mut static_builder = log::RecordBuilder::default();
    static_builder
        .module_path_static(Some("staticmod"))
        .file_static(Some("staticfile"));
    let static_record = static_builder.build();
    println!(
        "static={}",
        static_record.module_path() == Some("staticmod")
            && static_record.file() == Some("staticfile")
            && static_record.level() == Level::Info
    );

    let mut effects = 0u32;
    forward::<Tape>(&{ effects += 1; Tape }, &custom);
    <&Tape as Log>::log(&&Tape, &{ effects += 1; custom });
    println!("forward={}", effects == 2);
}
'''

LEVELS = [".Warn", ".Info", ".Debug", ".Warn", ".Warn"]
TARGETS = ["hit", "hit", "hit", "miss", "hité🦀"]


def blood_string(text: str) -> str:
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'


def behavior(results: list[bool]) -> str:
    lines = [
        "namespace baport",
        "",
        "struct Tape { marker: u64 }",
        "impl BaTrait_Log for Tape {",
        "    fn enabled(arg0: Self, arg1: Metadata) -> bool {",
        "        (match arg1.level { .Error => true, .Warn => true, .Info => true, _ => false }) && arg1.target.len() != 4",
        "    }",
        "    fn log(arg0: Self, arg1: RecordView) -> () {",
        "        match Record__a__level(arg1) { .Warn => (), _ => assert false }",
        "        assert Record__a__target(arg1) == \"hité🦀\"",
        "        assert Record__a__module_path(arg1) == Option<str>.Some(\"server\")",
        "        assert Record__a__file(arg1) == Option<str>.Some(\"app.rs\")",
        "        assert Record__a__line(arg1) == Option<u32>.Some(433u32)",
        "    }",
        "    fn flush(arg0: Self) -> () { () }",
        "}",
        "",
        'test "private enabled metadata builder matches Rust" {',
    ]
    for result, level, target in zip(results, LEVELS, TARGETS):
        call = f"enabled<Tape>(Tape {{ marker: 0 }}, {level}, {blood_string(target)})"
        lines.append(f"    assert {call}" if result else f"    assert !{call}")
    lines.append("}")
    lines.extend([
        "",
        'test "record builder empty arguments and writeback match Rust" {',
        "    let default = RecordBuilder__a__build(RecordBuilder_____default())",
        "    match Record__a__level(default) { .Info => (), _ => assert false }",
        '    assert Record__a__target(default) == ""',
        "    assert Record__a__module_path(default) == Option<str>.None",
        "    assert Record__a__file(default) == Option<str>.None",
        "    assert Record__a__line(default) == Option<u32>.None",
        "",
        "    let builder = Record__a__builder()",
        "    let ignored_level = RecordBuilder__a__level(mut builder, Level.Warn)",
        '    let ignored_target = RecordBuilder__a__target(mut builder, "hité🦀")',
        '    let ignored_module = RecordBuilder__a__module_path(mut builder, Option<str>.Some("server"))',
        '    let ignored_file = RecordBuilder__a__file(mut builder, Option<str>.Some("app.rs"))',
        "    let ignored_line = RecordBuilder__a__line(mut builder, Option<u32>.Some(433u32))",
        "    let custom = RecordBuilder__a__build(builder)",
        "    match Record__a__level(custom) { .Warn => (), _ => assert false }",
        '    assert Record__a__target(custom) == "hité🦀"',
        '    assert Record__a__module_path(custom) == Option<str>.Some("server")',
        '    assert Record__a__file(custom) == Option<str>.Some("app.rs")',
        "    assert Record__a__line(custom) == Option<u32>.Some(433u32)",
        "",
        "    let ignored_level2 = RecordBuilder__a__level(mut builder, Level.Info)",
        '    let ignored_target2 = RecordBuilder__a__target(mut builder, "next")',
        "    let reused = RecordBuilder__a__build(builder)",
        "    match Record__a__level(reused) { .Info => (), _ => assert false }",
        '    assert Record__a__target(reused) == "next"',
        "    match Record__a__level(custom) { .Warn => (), _ => assert false }",
        '    assert Record__a__target(custom) == "hité🦀"',
        "",
        "    let static_builder = RecordBuilder_____default()",
        '    let ignored_static_module = RecordBuilder__a__module_path_static(mut static_builder, Option<str>.Some("staticmod"))',
        '    let ignored_static_file = RecordBuilder__a__file_static(mut static_builder, Option<str>.Some("staticfile"))',
        "    let static_record = RecordBuilder__a__build(static_builder)",
        '    assert Record__a__module_path(static_record) == Option<str>.Some("staticmod")',
        '    assert Record__a__file(static_record) == Option<str>.Some("staticfile")',
        "    match Record__a__level(static_record) { .Info => (), _ => assert false }",
        "}",
        "",
        'test "reference blanket log forwards a partial record view" {',
        "    let builder = Record__a__builder()",
        "    let ignored_level = RecordBuilder__a__level(mut builder, Level.Warn)",
        '    let ignored_target = RecordBuilder__a__target(mut builder, "hité🦀")',
        '    let ignored_module = RecordBuilder__a__module_path(mut builder, Option<str>.Some("server"))',
        '    let ignored_file = RecordBuilder__a__file(mut builder, Option<str>.Some("app.rs"))',
        "    let ignored_line = RecordBuilder__a__line(mut builder, Option<u32>.Some(433u32))",
        "    let custom = RecordBuilder__a__build(builder)",
        "    let effects = 0u32",
        "    _T_log<Tape>({ effects += 1u32; Tape { marker: 0 } }, custom)",
        "    _T_log<Tape>(Tape { marker: 0 }, { effects += 1u32; custom })",
        "    assert effects == 2u32",
        "}",
    ])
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
        if len(lines_out) != 10:
            raise RuntimeError(f"expected 10 oracle results, got {len(lines_out)}")
        results = [line == "true" for line in lines_out[:5]]
        record_checks = lines_out[5:]
        if record_checks != ["default=true", "custom=true", "reused=true", "static=true", "forward=true"]:
            raise RuntimeError(f"Rust record oracle failed: {record_checks}")
        port_copy = work / "port"
        shutil.copytree(args.port, port_copy)
        (port_copy / "behavior.blood").write_text(behavior(results))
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
        if "executed=3 passed=3" not in test.stdout + test.stderr:
            print("expected executed=3 passed=3", file=sys.stderr)
            return 1
    print("log enabled, record builders, and reference log forwarding: Rust oracle and native Blood matched 5 logger cases plus default/custom/reused/static/forward records")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
