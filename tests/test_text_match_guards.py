import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/').skip(1) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => { parts.pop(); }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

pub fn events(x: u32) -> u32 {
    let mut log = 0;
    let s = match x % 4 { 0 => ".", 1 => "..", 2 => "a", _ => "" };
    match { log += 1; s } {
        "" | "." => log = log * 10 + 2,
        ".." if {
            log = log * 10 + 3;
            if x % 7 == 0 { return log * 10 + 4; }
            x % 3 == 0
        } => log = log * 10 + 5,
        _ => log = log * 10 + 6,
    }
    log
}

pub fn loop_exit(x: u32) -> u32 {
    let mut log = 0;
    for i in 0..5 {
        let s = if i % 2 == 1 { "a" } else { "b" };
        let step = match s {
            "b" if {
                log += 10;
                if x % 5 == i { break; }
                if x % 7 == i { continue; }
                x % 3 == i
            } => 2,
            _ => 1,
        };
        log += step;
    }
    log
}

fn optional(x: u32) -> Option<u32> {
    let maybe = if x % 2 == 0 { None } else { Some(x % 100) };
    let s = if x % 3 == 1 { "a" } else { "ok" };
    let v = match s {
        "ok" if maybe? < 60 => 1,
        _ => 42,
    };
    Some(v)
}

pub fn propagate(x: u32) -> u32 { optional(x).unwrap_or(0) }

pub fn binding_guard(s: &str) -> usize {
    match s {
        "ok" if let Some(x) = s.strip_prefix("o") => x.len(),
        _ => 0,
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextMatchGuards(unittest.TestCase):
    def test_literal_guard_and_fallback(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "guards.rs"
            source.write_text(SOURCE)
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "128"],
                           check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(report["verified_symbols"], ["events", "loop_exit", "propagate"])
            self.assertEqual(report["verified_samples"], 384)
            todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(todos, {"binding_guard": "match guard"})
            # Verification may emit only the functions with a scalar ABI.
            full = Path(tmp) / "full"
            subprocess.run([*CLI, source, full], check=True, stdout=subprocess.DEVNULL)
            (full / "guards_test.blood").write_text("""namespace baport
test "ordered text guards" {
    assert normalize("/") == ""
    assert normalize("/..") == ".."
    assert normalize("/../../a//./b/../..") == "../.."
    assert normalize("/猫/../λ/./a/..") == "λ"
    assert events(0) == 12
    assert events(1) == 136
    assert events(2) == 16
    assert events(9) == 135
    assert events(21) == 134
}
""")
            subprocess.run(["blood", "check"], cwd=full, check=True)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=full, check=True)
