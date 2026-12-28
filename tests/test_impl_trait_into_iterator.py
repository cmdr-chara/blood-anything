"""Opaque impl-trait IntoIterator inputs keep one symbolic witness row."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub fn pack_impl(v: impl IntoIterator<Item = bool>) -> u64 {
    let mut out = 0u64;
    for bit in v {
        out = (out << 1) | u64::from(bit);
    }
    out
}

pub fn sum_impl(v: impl IntoIterator<Item = u8>) -> u64 {
    let mut out = 0u64;
    for byte in v {
        out = out * 13 + u64::from(byte);
    }
    out
}

pub fn pack_generic<I: IntoIterator<Item = bool>>(v: I) -> u64 {
    let mut out = 0u64;
    for bit in v {
        out = (out << 1) | u64::from(bit);
    }
    out
}

pub fn count_mutable<'a>(v: impl IntoIterator<Item = &'a mut bool>) -> usize {
    let mut n = 0;
    for bit in v {
        if *bit { n += 1; }
    }
    n
}
'''

ORACLE = r'''
struct BoolSource { start: u64, end: u64 }
struct BoolCursor { current: u64, end: u64 }
impl IntoIterator for BoolSource {
    type Item = bool;
    type IntoIter = BoolCursor;
    fn into_iter(self) -> BoolCursor {
        BoolCursor { current: self.start, end: self.end }
    }
}
impl Iterator for BoolCursor {
    type Item = bool;
    fn next(&mut self) -> Option<bool> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(n % 3 != 0)
    }
}
struct ByteSource { start: u64, end: u64 }
struct ByteCursor { current: u64, end: u64 }
impl IntoIterator for ByteSource {
    type Item = u8;
    type IntoIter = ByteCursor;
    fn into_iter(self) -> ByteCursor {
        ByteCursor { current: self.start, end: self.end }
    }
}
impl Iterator for ByteCursor {
    type Item = u8;
    fn next(&mut self) -> Option<u8> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(((n * 7 + 1) % 11) as u8)
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}impl trait opaque iterators\u{22} {{");
    for (start, end) in [(0u64, 6u64), (1, 9), (5, 5)] {
        let value = pack_impl(BoolSource { start, end });
        println!("    assert pack_impl<BoolCursor, BoolSource>(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
        let generic = pack_generic(BoolSource { start, end });
        println!("    assert pack_generic<BoolCursor, BoolSource>(BoolSource {{ start: {start}u64, end: {end}u64 }}) == {generic}u64");
    }
    for (start, end) in [(0u64, 5u64), (2, 9), (7, 7)] {
        let value = sum_impl(ByteSource { start, end });
        println!("    assert sum_impl<ByteCursor, ByteSource>(ByteSource {{ start: {start}u64, end: {end}u64 }}) == {value}u64");
    }
    println!("}}");
}
'''

WITNESSES = r'''
struct BoolSource { start: u64, end: u64 }
struct BoolCursor { current: u64, end: u64 }
impl BaTrait_std_iter_Iterator<bool> for BoolCursor {}
impl BaTrait_std_iter_IntoIterator<bool, BoolCursor> for BoolSource {
    fn into_iter(move arg0: Self) -> BoolCursor {
        BoolCursor { current: arg0.start, end: arg0.end }
    }
    fn into_iter_next(mut arg0: BoolCursor) -> Option<bool> {
        if arg0.current >= arg0.end { return .None }
        let n = arg0.current
        arg0.current += 1
        .Some((n % 3) != 0)
    }
}
struct ByteSource { start: u64, end: u64 }
struct ByteCursor { current: u64, end: u64 }
impl BaTrait_std_iter_Iterator<u8> for ByteCursor {}
impl BaTrait_std_iter_IntoIterator<u8, ByteCursor> for ByteSource {
    fn into_iter(move arg0: Self) -> ByteCursor {
        ByteCursor { current: arg0.start, end: arg0.end }
    }
    fn into_iter_next(mut arg0: ByteCursor) -> Option<u8> {
        if arg0.current >= arg0.end { return .None }
        let n = arg0.current
        arg0.current += 1
        .Some((((n * 7) + 1) % 11).to_u8())
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ImplTraitIntoIterator(unittest.TestCase):
    def test_mixed_opaque_items_share_symbolic_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE)
            oracle_binary = root / "oracle"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition=2024", oracle_source, "-o", oracle_binary],
                check=True,
                capture_output=True,
            )
            oracle = subprocess.run([oracle_binary], check=True, capture_output=True, text=True)

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("pack_impl", "sum_impl", "pack_generic"):
                self.assertIsNone(todos[name], name)
            self.assertEqual(todos["count_mutable"], "borrowed trait operation result")
            generated = (port / "port.blood").read_text()
            self.assertIn(
                "fn into_iter_next(mut arg0: Self_IntoIter) -> Option<Self_Item>",
                generated,
            )
            with (port / "impl_trait_test.blood").open("w") as output:
                output.write("namespace baport\n")
                output.write(WITNESSES)
                output.write(oracle.stdout.split("namespace baport\n", 1)[1])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "impl_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
