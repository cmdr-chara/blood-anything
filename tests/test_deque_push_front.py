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
CHECKOUT = Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else next(
    (candidate for candidate in [ROOT.parent / "clones" / "itertools", Path("/home/ubuntu/repos/clones/itertools")] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "itertools",
)

STANDALONE = r'''
use std::collections::VecDeque;
pub struct Token { pub tag: u64, pub payload: Vec<u64> }
pub fn push_front_direct<T>(d: &mut VecDeque<T>, x: T) { d.push_front(x) }
pub fn affine_order() -> u64 {
    let mut d = VecDeque::new();
    d.push_back(Token { tag: 1, payload: vec![10] });
    push_front_direct(&mut d, Token { tag: 2, payload: vec![20] });
    let a = d.pop_front().unwrap();
    let b = d.pop_front().unwrap();
    a.tag * 1000 + a.payload[0] * 100 + b.tag * 10 + b.payload[0]
}
pub fn scalar_order() -> u64 {
    let mut d = VecDeque::new();
    d.push_back(1u64);
    push_front_direct(&mut d, 2u64);
    let a = d.pop_front().unwrap();
    let b = d.pop_front().unwrap();
    a * 10 + b
}
pub fn push_borrowed<'a>(d: &mut VecDeque<&'a u64>, x: &'a u64) { d.push_front(x) }
'''

REAL_WITNESS = r'''
pub struct VecWheel { next: u64, end: u64 }

fn vec_step(mut arg0: VecWheel) -> Option<Vec<u64>> {
    if arg0.next >= arg0.end {
        Option<Vec<u64>>.None
    } else {
        let out = arg0.next
        arg0.next += 1u64
        Option<Vec<u64>>.Some([out, out + 10u64])
    }
}

fn vec_cmp(arg0: Vec<u64>, arg1: Vec<u64>) -> Ext_std__cmp__Ordering {
    let i: u64 = 0u64
    while i < arg0.len() && i < arg1.len() {
        if arg0[i] < arg1[i] { return Ext_std__cmp__Ordering.Less }
        if arg0[i] > arg1[i] { return Ext_std__cmp__Ordering.Greater }
        i += 1u64
    }
    if arg0.len() < arg1.len() {
        Ext_std__cmp__Ordering.Less
    } else if arg0.len() > arg1.len() {
        Ext_std__cmp__Ordering.Greater
    } else {
        Ext_std__cmp__Ordering.Equal
    }
}

impl BaTrait_std_iter_Iterator<Vec<u64>> for VecWheel {
    fn all_G(mut arg0: Self, arg1: (move Vec<u64>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: Vec<u64>) -> Vec<u64> { arg0.clone() }
    fn item_eq(a: Vec<u64>, b: Vec<u64>) -> bool { a == b }
    fn item_ne(a: Vec<u64>, b: Vec<u64>) -> bool { a != b }
    fn item_cmp(arg0: Vec<u64>, arg1: Vec<u64>) -> Ext_std__cmp__Ordering { vec_cmp(arg0, arg1) }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<Vec<u64>> {
        let out: Vec<Vec<u64>> = []
        while arg0.next < arg0.end {
            out.push([arg0.next, arg0.next + 10u64])
            arg0.next += 1u64
        }
        out
    }
    fn item_lt(arg0: Vec<u64>, arg1: Vec<u64>) -> bool {
        match vec_cmp(arg0, arg1) { .Less => true, _ => false }
    }
    fn last(move arg0: Self) -> Option<Vec<u64>> {
        if arg0.next >= arg0.end { Option<Vec<u64>>.None } else { Option<Vec<u64>>.Some([arg0.end - 1u64, arg0.end + 9u64]) }
    }
    fn next(mut arg0: Self) -> Option<Vec<u64>> { vec_step(mut arg0) }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<Vec<u64>> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        vec_step(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}

fn enc_vec(x: Option<Vec<u64>>) -> u64 {
    match x {
        .Some(v) => v[0] * 100u64 + v[1],
        .None => 0u64,
    }
}
'''

REAL_ORACLE = r'''
use itertools::peek_nth;
struct VecWheel { next: u64, end: u64 }
impl Iterator for VecWheel {
    type Item = Vec<u64>;
    fn next(&mut self) -> Option<Vec<u64>> {
        if self.next >= self.end {
            None
        } else {
            let out = self.next;
            self.next += 1;
            Some(vec![out, out + 10])
        }
    }
}
fn enc(x: Option<Vec<u64>>) -> u64 {
    match x { Some(v) => v[0] * 100 + v[1], None => 0 }
}
fn main() {
    let mut p = peek_nth(VecWheel { next: 0, end: 3 });
    println!("accept_first:{}", enc(p.next_if(|x| x[0] == 0)));
    println!("reject_second:{}", enc(p.next_if(|x| x[0] == 0)));
    println!("pushed_back:{}", enc(p.next()));
    println!("accept_third:{}", enc(p.next_if(|x| x[0] == 2)));
    println!("empty:{}", enc(p.next_if(|_| true)));
}
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and rustup")
class DequePushFront(unittest.TestCase):
    def test_affine_owned_push_front_and_borrowed_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "deque.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + '\nfn main() { println!("{}:{}", affine_order(), scalar_order()); }\n')
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout.strip(), "4020:21")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["push_front_direct"]["todo"])
            self.assertIsNone(items["affine_order"]["todo"])
            self.assertIsNone(items["scalar_order"]["todo"])
            self.assertEqual(items["push_borrowed"]["todo"], "deque edit requires owned data")

            test = port / "deque_test.blood"
            test.write_text(r'''namespace baport

test "deque push front affine" {
    assert affine_order() == 4020u64
    assert scalar_order() == 21u64
    let d: Vec<Token> = [Token { tag: 7, payload: [70u64] }]
    push_front_direct<Token>(mut d, move Token { tag: 8, payload: [80u64] })
    assert d.len() == 2u64
    assert d[0].tag == 8u64
    assert d[0].payload[0] == 80u64
    assert d[1].tag == 7u64
    assert d[1].payload[0] == 70u64
    let s: Vec<u64> = [7u64]
    push_front_direct__u64(mut s, 8u64)
    assert s == [8u64, 7u64]
}
''')
            native, check = native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_peek_nth_next_if_affine_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peeknth-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            rows = dict(line.split(":", 1) for line in oracle_run.stdout.splitlines())
            self.assertEqual(rows, {
                "accept_first": "10",
                "reject_second": "0",
                "pushed_back": "111",
                "accept_third": "212",
                "empty": "0",
            })

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["peek_nth::PeekNth::<I>::next_if"]["todo"])
            self.assertIsNone(items["<peek_nth::PeekNth<I> as std::iter::Iterator>::next"]["todo"])

            test = port / "peeknth_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
test "peek nth next_if affine" {
    let p = PeekNth<VecWheel, Vec<u64>> { iter: Ext_std__iter__Fuse<VecWheel> { iter: .Some(VecWheel { next: 0u64, end: 3u64 }) }, buf: [] }
    assert enc_vec(peek_nth__PeekNth_I__next_if<Vec<u64>, VecWheel>(mut p, { (x: Vec<u64>) -> bool => x[0] == 0u64 })) == 10u64
    assert enc_vec(peek_nth__PeekNth_I__next_if<Vec<u64>, VecWheel>(mut p, { (x: Vec<u64>) -> bool => x[0] == 0u64 })) == 0u64
    assert enc_vec(peek_nth__PeekNth_I__next<Vec<u64>, VecWheel>(mut p)) == 111u64
    assert enc_vec(peek_nth__PeekNth_I__next_if<Vec<u64>, VecWheel>(mut p, { (x: Vec<u64>) -> bool => x[0] == 2u64 })) == 212u64
    assert enc_vec(peek_nth__PeekNth_I__next_if<Vec<u64>, VecWheel>(mut p, { (x: Vec<u64>) -> bool => true })) == 0u64
}
'''
            )
            native, check = native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
