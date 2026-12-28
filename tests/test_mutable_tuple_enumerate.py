"""Differential tests for nested mutable tuple bindings in enumerate loops."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn renumber(data: &mut [(usize, u8)]) {
    for (counter, (position, key)) in data.iter_mut().enumerate() {
        *position = counter;
        *key = (counter + 1) as u8;
    }
}

pub fn renumber_window(data: &mut [(usize, u8)]) {
    for (counter, (_, key)) in data.iter_mut().enumerate().skip(1).take(2) {
        *key = (counter + 10) as u8;
    }
}

pub fn fill_copy<T: Copy>(data: &mut [(usize, T)], value: T) {
    for (_, (_, key)) in data.iter_mut().enumerate() {
        *key = value;
    }
}

pub fn fill_u8_caller(data: &mut [(usize, u8)]) {
    fill_copy(data, 7u8);
}

pub fn owned_noncopy_negative(rows: Vec<(usize, std::cell::Cell<u8>)>) -> usize {
    let mut out = 0usize;
    for (index, _) in rows {
        out += index;
    }
    out
}
'''

ORACLE = SOURCE + r'''
fn rows(values: &[(usize, u8)]) -> String {
    values.iter().map(|(index, key)| format!("({index}u64, {key}u8)")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}mutable tuple enumerate\u{22} {{");
    for (case, input) in [
        (0usize, vec![(10usize, 90u8), (20, 80), (30, 70)]),
        (1, vec![]),
    ] {
        let mut actual = input.clone();
        renumber(&mut actual);
        println!("    let rows{case}: Vec<(u64, u8)> = [{}]", rows(&input));
        println!("    renumber(mut rows{case}[..])");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert rows{case}[{index}] == ({}u64, {}u8)", value.0, value.1);
        }
    }
    let input = vec![(1usize, 90u8), (2, 80), (3, 70), (4, 60)];
    let mut actual = input.clone();
    renumber_window(&mut actual);
    println!("    let window: Vec<(u64, u8)> = [{}]", rows(&input));
    println!("    renumber_window(mut window[..])");
    for (index, value) in actual.iter().enumerate() {
        println!("    assert window[{index}] == ({}u64, {}u8)", value.0, value.1);
    }
    let generic_input = vec![(1usize, 3u8), (2, 4u8)];
    let mut generic_actual = generic_input.clone();
    fill_copy(&mut generic_actual, 7u8);
    println!("    let generic8: Vec<(u64, u8)> = [{}]", rows(&generic_input));
    println!("    fill_copy<u8>(mut generic8[..], 7u8)");
    for (index, value) in generic_actual.iter().enumerate() {
        println!("    assert generic8[{index}] == ({}u64, {}u8)", value.0, value.1);
    }
    let spec_input = vec![(7usize, 1u8), (8, 2u8)];
    let mut spec_actual = spec_input.clone();
    fill_copy(&mut spec_actual, 9u8);
    println!("    let spec8: Vec<(u64, u8)> = [{}]", rows(&spec_input));
    println!("    fill_copy__u8(mut spec8[..], 9u8)");
    for (index, value) in spec_actual.iter().enumerate() {
        println!("    assert spec8[{index}] == ({}u64, {}u8)", value.0, value.1);
    }
    let caller_input = vec![(5usize, 1u8), (6, 2u8)];
    let mut caller_actual = caller_input.clone();
    fill_u8_caller(&mut caller_actual);
    println!("    let caller: Vec<(u64, u8)> = [{}]", rows(&caller_input));
    println!("    fill_u8_caller(mut caller[..])");
    for (index, value) in caller_actual.iter().enumerate() {
        println!("    assert caller[{index}] == ({}u64, {}u8)", value.0, value.1);
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableTupleEnumerate(unittest.TestCase):
    def test_nested_mutable_tuple_bindings_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "tuple_enumerate_fixture.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["renumber", "renumber_window", "fill_copy", "fill_u8_caller"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["owned_noncopy_negative"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            run = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            (port / "tuple_test.blood").write_text(run.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "tuple_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
