import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
BLOOD = shutil.which("blood")

SOURCE = r'''
pub fn rows(dst: &mut [u64], stride: usize, height: usize) {
    for (row, y) in dst.chunks_exact_mut(stride).zip(0..height) { for c in 0..stride { row[c] = y as u64; } }
}
pub fn four(a: &[u64], b: &[u64], buf: &mut [u64], out: &mut [u64]) {
    for (((n, p), s), d) in a.iter().zip(b.iter()).zip(buf.iter_mut()).zip(out.iter_mut()) {
        let acc = *s; *d = acc; *s = acc + *n - *p;
    }
}
pub fn four_gen<T: Copy + std::ops::Add<Output = T>>(a: &[T], b: &[T], buf: &mut [T], out: &mut [T]) {
    for (((n, p), s), d) in a.iter().zip(b.iter()).zip(buf.iter_mut()).zip(out.iter_mut()) {
        let acc = *s; *d = acc; *s = acc + *n + *p;
    }
}
pub fn arrays<const CN: usize>(a: &[u64], b: &[u64], out: &mut [u64]) {
    let o = out.as_chunks_mut::<CN>().0.iter_mut();
    let x = a.as_chunks::<CN>().0.iter();
    let y = b.as_chunks::<CN>().0.iter();
    for ((d, p), n) in o.zip(x).zip(y) { for c in 0..CN { d[c] = p[c] + n[c]; } }
}
pub fn later<T: Copy>(a: &[T], buf: &mut [T], out: &mut [T]) {
    for ((n, s), d) in a.iter().zip(buf.iter_mut()).zip(out.iter_mut()) {
        let acc = *s; *s = *n; *d = acc;
    }
}
pub fn window<T: Copy, const CN: usize>(a: &[T], out: &mut [T], from: usize, to: usize) {
    let out = &mut out[from * CN..to * CN];
    let o = out.as_chunks_mut::<CN>().0.iter_mut();
    let x = a.as_chunks::<CN>().0.iter();
    let y = a[CN..].as_chunks::<CN>().0.iter();
    for ((d, p), n) in o.zip(x).zip(y) { for c in 0..CN { let old = d[c]; d[c] = n[c]; if c > 0 { d[c - 1] = p[c]; } let _ = old; } }
}
pub fn pair<const CN: usize>(a: &[u64], out: &mut [u64]) {
    let o = out.as_chunks_mut::<CN>().0.iter_mut();
    for (v, d) in a.iter().zip(o) { d[0] = *v; d[CN - 1] += *v; }
}
'''

NEGATIVE = r'''
fn keep<const CN: usize>(row: &mut [u64; CN]) { row[0] = 1; }
pub fn escapes<const CN: usize>(a: &[u64], out: &mut [u64]) {
    for (v, d) in a.iter().zip(out.as_chunks_mut::<CN>().0.iter_mut()) { keep(d); d[0] += *v; }
}
'''

ORACLE = r'''
fn list(v: &[u64]) -> String { format!("{v:?}") }
fn emit(call: &str, args: &[&[u64]], outs: &[(&str, &[u64], &[u64])]) {
    println!("    {{");
    for (i, a) in args.iter().enumerate() { println!("        let a{i}: Vec<u64> = {}", list(a)); }
    for (name, before, _) in outs { println!("        let {name}: Vec<u64> = {}", list(before)); }
    println!("        {call}");
    for (name, _, after) in outs {
        println!("        let want_{name}: Vec<u64> = {}", list(after));
        println!("        assert {name} == want_{name}");
    }
    println!("    }}");
}
fn widths<const CN: usize>() {
    for (n, m, k) in [(0, 0, 0), (12, 12, 12), (13, 7, 12), (5, 12, 11), (12, 3, 9)] {
        let a: Vec<u64> = (0..n).map(|x| x * 7 + 1).collect();
        let b: Vec<u64> = (0..m).map(|x| x * 5 + 2).collect();
        let before: Vec<u64> = (0..k).map(|x| 900 + x).collect();
        let mut out = before.clone();
        arrays::<CN>(&a, &b, &mut out);
        emit(&format!("arrays<K{CN}>(a0, a1, mut out)"), &[&a, &b], &[("out", &before, &out)]);
        let mut out = before.clone();
        pair::<CN>(&a, &mut out);
        emit(&format!("pair<K{CN}>(a0, mut out)"), &[&a], &[("out", &before, &out)]);
        if a.len() >= CN {
            for (from, to) in [(0, k as usize / CN), (1, k as usize / CN), (0, 0)] {
                if from > to { continue; }
                let mut out = before.clone();
                window::<u64, CN>(&a, &mut out, from, to);
                emit(&format!("window<u64, K{CN}>(a0, mut out, {from}, {to})"), &[&a], &[("out", &before, &out)]);
            }
        }
    }
}
fn main() {
    println!("test \"symbolic chunks\" {{");
    widths::<1>(); widths::<2>(); widths::<3>(); widths::<4>();
    for (n, k) in [(0, 0), (4, 4), (5, 3), (3, 5)] {
        let a: Vec<u64> = (0..n).map(|x| x * 7 + 100).collect();
        let b: Vec<u64> = (0..k).map(|x| x + 1).collect();
        let before: Vec<u64> = (0..4).map(|x| 900 + x).collect();
        let (mut buf, mut out) = (before.clone(), vec![0; 4]);
        later(&a, &mut buf, &mut out);
        emit("later<u64>(a0, mut buf, mut out)", &[&a], &[("buf", &before, &buf), ("out", &[0; 4], &out)]);
        let (mut buf, mut out) = (before.clone(), vec![0; 4]);
        four(&a, &b, &mut buf, &mut out);
        emit("four(a0, a1, mut buf, mut out)", &[&a, &b], &[("buf", &before, &buf), ("out", &[0; 4], &out)]);
        let (mut buf, mut out) = (before.clone(), vec![0; 4]);
        four_gen(&a, &b, &mut buf, &mut out);
        emit("four_gen<u64>(a0, a1, mut buf, mut out)", &[&a, &b], &[("buf", &before, &buf), ("out", &[0; 4], &out)]);
    }
    println!("}}");
}
'''


class SymbolicArrayChunks(unittest.TestCase):
    def translate(self, root, name, source):
        path = root / f"{name}.rs"
        path.write_text(source)
        port = root / f"{name}-port"
        done = subprocess.run([*CLI, path, port], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return port, {item["rust"]: item for item in json.loads((port / "translation.json").read_text())["functions"]}

    @unittest.skipUnless(BLOOD, "requires Blood")
    def test_chunks_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, items = self.translate(root, "chunks", SOURCE)
            self.assertEqual({name for name, item in items.items() if item["todo"]}, set())
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2021", oracle, "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            cases = subprocess.run([binary], capture_output=True, text=True, check=True).stdout
            self.assertGreater(cases.count("assert"), 60)
            text = (port / "port.blood").read_text()
            keys = "".join(
                f"struct K{n} {{}}\nimpl BaConst_usize for K{n} {{ fn value() -> u64 {{ {n} }} }}\n"
                for n in range(1, 5)
            )
            (port / "port.blood").write_text(text + "\n" + keys + cases)
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            check = subprocess.run(
                [BLOOD, "--db", root / "check.db", "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                [BLOOD, "--db", root / "native.db", "test", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_escaping_chunk_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            _, items = self.translate(Path(temporary), "negative", NEGATIVE)
            self.assertTrue(items["escapes"]["todo"])


if __name__ == "__main__":
    unittest.main()
