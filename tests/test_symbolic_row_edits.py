"""Const-generic row views preserve bounds, partial tails and Clone semantics."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub fn pad<T: Copy, const N: usize>(
    input: &[T], output: &mut [T], start: usize, count: usize, border: usize,
) {
    let source = input.as_chunks::<N>().0;
    let target = output.as_chunks_mut::<N>().0;
    let rows = &source[start..][..count];
    assert_eq!(rows.len(), count);
    assert_eq!(target.len(), count + 2 * border);
    target[border..border + count].copy_from_slice(rows);
    target[..border].fill(*rows.first().unwrap());
    target[border + count..].fill(*rows.last().unwrap());
}
pub fn escaped<const N: usize>(input: &[u8]) -> &[[u8; N]] {
    let rows = input.as_chunks::<N>().0;
    rows
}
pub fn other_value<T: Copy, const N: usize>(output: &mut [T], value: T) {
    let rows = output.as_chunks_mut::<N>().0;
    rows.fill([value; N]);
}
pub fn mutable_input<const N: usize>(input: &mut [u8], output: &mut [u8]) {
    let source = input.as_chunks_mut::<N>().0;
    let target = output.as_chunks_mut::<N>().0;
    target.copy_from_slice(source);
}
'''

ORACLE = r'''
fn cases<const N: usize>() {
    for (start, count, border) in [(0, 3, 0), (1, 2, 1), (2, 1, 3)] {
        let input: Vec<u64> = (1..5 * N).map(|x| (x * 7) as u64).collect();
        let before = vec![900u64; (count + 2 * border + 1) * N - 1];
        let mut output = before.clone();
        pad::<u64, N>(&input, &mut output, start, count, border);
        println!("    {{");
        println!("        let input: Vec<u64> = {input:?}");
        println!("        let output: Vec<u64> = {before:?}");
        println!("        pad<u64, K{N}>(input, mut output, {start}, {count}, {border})");
        println!("        let expected: Vec<u64> = {output:?}");
        println!("        assert output == expected");
        println!("    }}");
    }
}
#[derive(Copy)]
struct Probe(u64);
impl Clone for Probe {
    fn clone(&self) -> Self { Probe(self.0 + 1) }
    fn clone_from(&mut self, other: &Self) { self.0 += other.0; }
}
fn main() {
    println!("test \"row edits\" {{");
    cases::<1>(); cases::<2>(); cases::<3>(); cases::<5>();
    let mut output = [Probe(90); 12];
    pad::<Probe, 2>(&[Probe(3), Probe(4), Probe(5), Probe(6)], &mut output, 0, 2, 2);
    println!("    let probes: Vec<Probe> = [Probe {{ value: 3 }}, Probe {{ value: 4 }}, Probe {{ value: 5 }}, Probe {{ value: 6 }}]");
    println!("    let out: Vec<Probe> = []");
    println!("    for i in 0u64..12 {{ out.push(Probe {{ value: 90 }}) }}");
    println!("    pad<Probe, K2>(probes, mut out, 0, 2, 2)");
    for (i, p) in output.iter().enumerate() {
        println!("    assert out[{i}].value == {}", p.0);
    }
    println!("}}");
}
'''

WITNESSES = '''
@derive(Copy)
struct Probe { value: u64 }
impl BaTrait_std_marker_Copy for Probe {
    fn copy_value(value: Self) -> Self { value }
}
impl BaTrait_std_clone_Clone for Probe {
    fn clone_op(value: Self) -> Self { Probe { value: value.value + 1 } }
    fn clone_from(mut value: Self, other: Self) -> () { value.value += other.value }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SymbolicRowEdits(unittest.TestCase):
    def test_padding_matches_rust_and_unsupported_views_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["pad"])
            for name in ("escaped", "other_value", "mutable_input"):
                self.assertTrue(items[name], name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2021", oracle, "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            cases = subprocess.check_output([binary], text=True)
            self.assertEqual(cases.count("assert"), 24)
            keys = "".join(
                f"struct K{n} {{}}\nimpl BaConst_usize for K{n} {{ fn value() -> u64 {{ {n} }} }}\n"
                for n in (1, 2, 3, 5)
            )
            with (port / "port.blood").open("a") as output:
                output.write(WITNESSES + keys + cases)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "--db", root / "native.db", "test", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
