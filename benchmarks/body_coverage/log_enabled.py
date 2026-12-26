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
        assert_eq!(record.args().as_str(), Some("literal 🦀"));
        assert_eq!(format!("{}", record.args()), "literal 🦀");
        assert_eq!(format!("{:>12}", record.args()), "literal 🦀");
    }
    fn flush(&self) {}
}

struct PrintLog;
impl Log for PrintLog {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool { true }
    fn log(&self, record: &Record<'_>) {
        println!("log_level={}", record.level() == Level::Warn);
        println!("log_target={}", record.target());
        println!("log_module={}", record.module_path().unwrap());
        println!("log_file={}", record.file().unwrap());
        println!("log_line={}", record.line().unwrap());
        println!("log_args={:?}", record.args().as_str());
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
        .line(Some(433))
        .args(format_args!("literal 🦀"));
    let custom = builder.build();
    println!(
        "custom={}",
        custom.level() == Level::Warn
            && custom.target() == "hité🦀"
            && custom.module_path() == Some("server")
            && custom.file() == Some("app.rs")
            && custom.line() == Some(433)
            && custom.args().as_str() == Some("literal 🦀")
            && custom.args().to_string() == "literal 🦀"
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

    let location = log::__private_api::loc();
    let mut log_effects = 0u32;
    log::__private_api::log(
        { log_effects = log_effects * 10 + 1; PrintLog },
        { log_effects = log_effects * 10 + 2; format_args!("literal 🦀") },
        Level::Warn,
        &{ log_effects = log_effects * 10 + 3; ("hité🦀", "server", location) },
        { log_effects = log_effects * 10 + 4; () },
    );
    println!("log_effects={log_effects}");
}
'''

LEVELS = [".Warn", ".Info", ".Debug", ".Warn", ".Warn"]
TARGETS = ["hit", "hit", "hit", "miss", "hité🦀"]


def blood_string(text: str) -> str:
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'


def behavior(results: list[bool], location_file: str, location_line: int) -> str:
    lines = [
        "namespace baport",
        "",
        "struct Tape { marker: u64 }",
        "impl BaTrait_Log for Tape {",
        "    fn enabled(arg0: Self, arg1: Metadata) -> bool {",
        "        (match arg1.level { .Error => true, .Warn => true, .Info => true, _ => false }) && arg1.target.len() != 4",
        "    }",
        "    fn log(arg0: Self, arg1: Record) -> () {",
        "        match Record__a__level(arg1) { .Warn => (), _ => assert false }",
        "        assert Record__a__target(arg1) == \"hité🦀\"",
        "        assert Record__a__module_path(arg1) == Option<str>.Some(\"server\")",
        "        assert Record__a__file(arg1) == Option<str>.Some(\"app.rs\")",
        "        assert Record__a__line(arg1) == Option<u32>.Some(433u32)",
        "        assert (Record__a__args(arg1).literal) == Option<str>.Some(\"literal 🦀\")",
        "        assert (Record__a__args(arg1).text) == \"literal 🦀\"",
        "    }",
        "    fn flush(arg0: Self) -> () { () }",
        "}",
        "",
        "struct PrintLog { marker: u64 }",
        "impl BaTrait_Log for PrintLog {",
        "    fn enabled(arg0: Self, arg1: Metadata) -> bool { true }",
        "    fn flush(arg0: Self) -> () { () }",
        "    fn log(arg0: Self, arg1: Record) -> () {",
        "        match Record__a__level(arg1) { .Warn => (), _ => assert false }",
        "        assert Record__a__target(arg1) == \"hité🦀\"",
        "        assert Record__a__module_path(arg1) == Option<str>.Some(\"server\")",
        "        assert Record__a__file(arg1) == Option<str>.Some(\"{location_file}\")",
        "        assert Record__a__line(arg1) == Option<u32>.Some({location_line}u32)",
        "        assert (Record__a__args(arg1).literal) == Option<str>.Some(\"literal 🦀\")",
        "        assert (Record__a__args(arg1).text) == \"literal 🦀\"",
        "    }",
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
        "    assert (Record__a__args(default).literal) == Option<str>.Some(\"\")",
        "",
        "    let builder = Record__a__builder()",
        "    let ignored_level = RecordBuilder__a__level(mut builder, Level.Warn)",
        '    let ignored_target = RecordBuilder__a__target(mut builder, "hité🦀")',
        '    let ignored_module = RecordBuilder__a__module_path(mut builder, Option<str>.Some("server"))',
        '    let ignored_file = RecordBuilder__a__file(mut builder, Option<str>.Some("app.rs"))',
        "    let ignored_line = RecordBuilder__a__line(mut builder, Option<u32>.Some(433u32))",
        "    let ignored_args = RecordBuilder__a__args(mut builder, BaFmtArguments { text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") })",
        "    let custom = RecordBuilder__a__build(builder)",
        "    match Record__a__level(custom) { .Warn => (), _ => assert false }",
        '    assert Record__a__target(custom) == "hité🦀"',
        '    assert Record__a__module_path(custom) == Option<str>.Some("server")',
        '    assert Record__a__file(custom) == Option<str>.Some("app.rs")',
        "    assert Record__a__line(custom) == Option<u32>.Some(433u32)",
        "    assert (Record__a__args(custom).literal) == Option<str>.Some(\"literal 🦀\")",
        "    assert (Record__a__args(custom).text) == \"literal 🦀\"",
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
        'test "reference blanket log forwards a record" {',
        "    let builder = Record__a__builder()",
        "    let ignored_level = RecordBuilder__a__level(mut builder, Level.Warn)",
        '    let ignored_target = RecordBuilder__a__target(mut builder, "hité🦀")',
        '    let ignored_module = RecordBuilder__a__module_path(mut builder, Option<str>.Some("server"))',
        '    let ignored_file = RecordBuilder__a__file(mut builder, Option<str>.Some("app.rs"))',
        "    let ignored_line = RecordBuilder__a__line(mut builder, Option<u32>.Some(433u32))",
        "    let ignored_args = RecordBuilder__a__args(mut builder, BaFmtArguments { text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") })",
        "    let custom = RecordBuilder__a__build(builder)",
        "    let effects = 0u32",
        "    _T_log<Tape>({ effects += 1u32; Tape { marker: 0 } }, custom)",
        "    _T_log<Tape>(Tape { marker: 0 }, { effects += 1u32; custom })",
        "    assert effects == 2u32",
        "}",
        "",
        'test "private log builds record with literal arguments and effects" {',
        "    let effects = 0u32",
        "    log(",
        "        { effects = effects * 10u32 + 1u32; PrintLog { marker: 0 } },",
        "        { effects = effects * 10u32 + 2u32; BaFmtArguments { text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") } },",
        "        Level.Warn,",
        "        { effects = effects * 10u32 + 3u32; (\"hité🦀\", \"server\", BaLocation { file: \"{location_file}\", line: {location_line}u32, column: 1u32 }) },",
        "        { effects = effects * 10u32 + 4u32; () }",
        "    )",
        "    assert effects == 1234u32",
        "}",
    ])
    return ("\n".join(lines) + "\n").replace("{location_file}", blood_string(location_file)[1:-1]).replace("{location_line}", str(location_line))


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
        if len(lines_out) != 17:
            raise RuntimeError(f"expected 17 oracle results, got {len(lines_out)}: {lines_out}")
        results = [line == "true" for line in lines_out[:5]]
        record_checks = lines_out[5:10]
        oracle_values = dict(line.split("=", 1) for line in lines_out[10:])
        if record_checks != ["default=true", "custom=true", "reused=true", "static=true", "forward=true"]:
            raise RuntimeError(f"Rust record oracle failed: {record_checks}")
        if oracle_values.get("log_level") != "true" or oracle_values.get("log_target") != "hité🦀" or oracle_values.get("log_module") != "server" or oracle_values.get("log_args") != 'Some("literal 🦀")' or oracle_values.get("log_effects") != "1234":
            raise RuntimeError(f"Rust private log oracle failed: {oracle_values}")
        location_file = oracle_values.get("log_file")
        location_line = oracle_values.get("log_line")
        if not location_file or not location_line or not location_line.isdigit():
            raise RuntimeError(f"missing Rust location oracle: {oracle_values}")
        port_copy = work / "port"
        shutil.copytree(args.port, port_copy)
        (port_copy / "behavior.blood").write_text(behavior(results, location_file, int(location_line)))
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
        if "executed=4 passed=4" not in test.stdout + test.stderr:
            print("expected executed=4 passed=4", file=sys.stderr)
            return 1
    print("log enabled, record builders, reference forwarding, and private log: Rust oracle and native Blood matched logger cases, records, location, literal arguments, and ordered effects")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
