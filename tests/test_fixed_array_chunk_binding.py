import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

PROBE = r'''
pub trait Convert<T>: Copy { fn convert(x: T) -> Self; }
impl Convert<u8> for u8 { fn convert(x: u8) -> Self { x } }

pub fn expand<From: Copy, Into: Copy + Convert<From>>(output: &mut Vec<Into>, buffer: &[From]) {
    output.resize(buffer.len() / 3 * 4, Into::convert(buffer[0]));
    let map_channel = <Into as Convert<From>>::convert;
    let buffer_chunks = buffer.as_chunks::<3>().0;
    let output_chunks = output.as_chunks_mut::<4>().0;
    for (&[r, g, b], out) in buffer_chunks.iter().zip(output_chunks) {
        *out = [map_channel(r), map_channel(g), map_channel(b), map_channel(r)];
    }
}
pub fn caller(output: &mut Vec<u8>, buffer: &[u8]) { expand::<u8, u8>(output, buffer) }

pub trait Clamp { fn clamp(x: i32) -> Self; }
impl Clamp for u8 {
    fn clamp(x: i32) -> Self {
        if x < 0 { 0 } else if x > 255 { 255 } else { x as u8 }
    }
}
fn apply<S, F: FnMut(i32) -> S>(mut f: F) -> S { f(7) }
pub fn pass_bound<S: Clamp>() -> S {
    let f = S::clamp;
    apply(f)
}
pub fn pass_caller() -> u8 { pass_bound::<u8>() }

pub trait Consume { fn consume(x: String) -> usize; }
impl Consume for u8 { fn consume(x: String) -> usize { x.len() } }
pub fn stored_noncopy<S: Consume>() -> usize {
    let f = S::consume;
    f(String::from("abcdef"))
}

pub fn computed_owner(output: &mut Vec<u8>, buffer: &[u8], start: usize) {
    let buffer_chunks = buffer.as_chunks::<3>().0;
    let output_chunks = output[start..].as_chunks_mut::<4>().0;
    for (&[r, g, b], out) in buffer_chunks.iter().zip(output_chunks) {
        *out = [r, g, b, r];
    }
}

pub fn noncopy_chunks(output: &mut Vec<String>, buffer: &[String]) {
    let buffer_chunks = buffer.as_chunks::<2>().0;
    let output_chunks = output.as_chunks_mut::<2>().0;
    for (&[ref a, ref b], out) in buffer_chunks.iter().zip(output_chunks) {
        *out = [a.clone(), b.clone()];
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FixedArrayChunkBinding(unittest.TestCase):
    def test_stored_chunk_views_match_rust_and_fragile_cases_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let mut output = Vec::new();
    expand::<u8, u8>(&mut output, &[1,2,3,4,5,6,7]);
    println!("expand={:?}", output);
    let mut second = vec![9];
    caller(&mut second, &[1,2,3]);
    println!("caller={:?}", second);
    println!("pass={}", pass_caller());
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            oracle = {}
            for part in run.stdout.replace(", ", ",").split():
                key, value = part.split("=", 1)
                oracle[key] = value

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["expand", "caller", "pass_bound", "pass_caller"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("unsupported function item binding", items["stored_noncopy"]["todo"])
            self.assertIn("mutable array chunks owner", items["computed_owner"]["todo"])
            self.assertIsNotNone(items["noncopy_chunks"]["todo"])

            text = (port / "port.blood").read_text()
            text += '''
impl BaTrait_Convert<u8> for u8 {
    fn convert_T(move x: u8) -> Self { u8_convert(x) }
}
'''
            (port / "port.blood").write_text(text)

            def blood_array(name):
                return "[" + ", ".join(x.strip() + "u8" for x in oracle[name].strip("[]").split(",")) + "]"

            (port / "chunk_binding_test.blood").write_text(
                f'''namespace baport

test "stored fixed array chunks" {{
    let direct: Vec<u8> = []
    expand<u8, u8>(mut direct, [1u8,2u8,3u8,4u8,5u8,6u8,7u8])
    assert direct == {blood_array("expand")}
    let spec: Vec<u8> = []
    expand__u8_u8(mut spec, [1u8,2u8,3u8,4u8,5u8,6u8,7u8])
    assert spec == {blood_array("expand")}
    let second: Vec<u8> = [9u8]
    caller(mut second, [1u8,2u8,3u8])
    assert second == {blood_array("caller")}
    assert pass_bound<u8>() == {oracle["pass"]}u8
    assert pass_bound__u8() == {oracle["pass"]}u8
    assert pass_caller() == {oracle["pass"]}u8
}}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "chunk_binding_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
