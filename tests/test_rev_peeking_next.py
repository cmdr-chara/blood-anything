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
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STANDALONE = r'''
pub struct Wheel { pub front: u64, pub back: u64, pub clones: u64, pub back_calls: u64 }
impl Clone for Wheel {
    fn clone(&self) -> Self {
        Wheel { front: self.front, back: self.back, clones: self.clones + 1, back_calls: self.back_calls }
    }
}
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.front >= self.back { None } else { let out = self.front; self.front += 1; Some(out) }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back - self.front;
        (n as usize, Some(n as usize))
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        self.back_calls += 1;
        if self.front >= self.back { None } else { self.back -= 1; Some(self.back + self.clones * 100) }
    }
}
pub trait PeekingNext: Iterator {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where Self: Sized, F: FnOnce(&Self::Item) -> bool;
}
impl PeekingNext for Wheel {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where F: FnOnce(&Self::Item) -> bool {
        let saved = self.clone();
        if let Some(r) = self.next() {
            if accept(&r) { Some(r) } else { *self = saved; None }
        } else { None }
    }
}
impl<I: Clone + PeekingNext + DoubleEndedIterator> PeekingNext for std::iter::Rev<I> {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where F: FnOnce(&Self::Item) -> bool {
        let saved_state = self.clone();
        if let Some(r) = self.next() {
            if !accept(&r) {
                *self = saved_state;
            } else {
                return Some(r)
            }
        }
        None
    }
}
pub struct NoCloneWheel { pub front: u64, pub back: u64 }
impl Iterator for NoCloneWheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.front >= self.back { None } else { let out = self.front; self.front += 1; Some(out) }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back - self.front;
        (n as usize, Some(n as usize))
    }
}
impl DoubleEndedIterator for NoCloneWheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.front >= self.back { None } else { self.back -= 1; Some(self.back) }
    }
}
pub fn rev_next<I: DoubleEndedIterator>(x: &mut std::iter::Rev<I>) -> Option<I::Item> { x.next() }
pub fn rev_back<I: DoubleEndedIterator>(x: &mut std::iter::Rev<I>) -> Option<I::Item> { x.next_back() }
pub fn rev_size_hint<I: DoubleEndedIterator>(x: &std::iter::Rev<I>) -> (usize, Option<usize>) { x.size_hint() }
pub fn rev_last<I: DoubleEndedIterator>(x: std::iter::Rev<I>) -> Option<I::Item> { x.last() }
pub mod user {
    pub trait DoubleEndedIterator {
        fn next_back(&mut self) -> Option<u64>;
    }
    impl DoubleEndedIterator for std::iter::Rev<crate::Wheel> {
        fn next_back(&mut self) -> Option<u64> { Some(77) }
    }
}
pub fn user_rev_back(x: &mut std::iter::Rev<Wheel>) -> Option<u64> {
    user::DoubleEndedIterator::next_back(x)
}
pub fn rev_size_hint_with_item<I: DoubleEndedIterator>(x: &std::iter::Rev<I>, marker: I::Item) -> ((usize, Option<usize>), I::Item) {
    (x.size_hint(), marker)
}

pub fn reject_then_read(it: &mut std::iter::Rev<Wheel>) -> (Option<u64>, Option<u64>) {
    (it.peeking_next(|_| false), rev_next(it))
}
pub fn wheel_back(it: &mut std::iter::Rev<Wheel>) -> Option<u64> { rev_back(it) }
pub fn wheel_hint(it: &std::iter::Rev<Wheel>) -> ((usize, Option<usize>), u64) { rev_size_hint_with_item(it, 9) }
'''

ORACLE_TAIL = r'''
fn enc(x: Option<u64>) -> u64 { x.unwrap_or(90) }
fn wheel() -> Wheel { Wheel { front: 1, back: 4, clones: 0, back_calls: 0 } }
fn main() {
    let mut concrete = wheel().rev();
    assert_eq!(wheel_hint(&concrete), ((3, Some(3)), 9));
    assert_eq!(reject_then_read(&mut concrete), (None, Some(103)));
    assert_eq!(wheel_back(&mut concrete), Some(1));
    let mut hit = wheel().rev();
    let mut hit_calls = 0u64;
    let hit_out = hit.peeking_next(|x| { hit_calls += 1; *x == 3 });
    let hit_next = rev_next(&mut hit);
    println!("hit:{}:{}:{}", hit_calls, enc(hit_out), enc(hit_next));

    let mut reject = wheel().rev();
    let mut reject_calls = 0u64;
    let reject_out = reject.peeking_next(|_| { reject_calls += 1; false });
    let reject_next = rev_next(&mut reject);
    println!("reject:{}:{}:{}", reject_calls, enc(reject_out), enc(reject_next));

    let mut empty = Wheel { front: 1, back: 1, clones: 0, back_calls: 0 }.rev();
    let mut empty_calls = 0u64;
    let empty_out = empty.peeking_next(|x| { empty_calls += 1; true });
    let empty_next = rev_next(&mut empty);
    println!("empty:{}:{}:{}", empty_calls, enc(empty_out), enc(empty_next));

    let mut repeat = wheel().rev();
    let first = repeat.peeking_next(|_| false);
    let second = repeat.peeking_next(|x| *x == 103);
    let after = rev_next(&mut repeat);
    println!("repeat:{}:{}:{}", enc(first), enc(second), enc(after));

    let mut reverse = wheel().rev();
    println!("back:{}", enc(rev_back(&mut reverse)));
    println!("user:{}", enc(user_rev_back(&mut reverse)));
    let hint_source = wheel().rev();
    let hint = rev_size_hint_with_item(&hint_source, 9);
    println!("hint:{}:{}:{}", hint.0.0, hint.0.1.unwrap_or(90), hint.1);
}
'''

REAL_ORACLE = r'''
use itertools::PeekingNext;
struct Wheel { front: u64, back: u64, clones: u64, back_calls: u64 }
impl Clone for Wheel {
    fn clone(&self) -> Self {
        Wheel { front: self.front, back: self.back, clones: self.clones + 1, back_calls: self.back_calls }
    }
}
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.front >= self.back { None } else { let out = self.front; self.front += 1; Some(out) }
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        self.back_calls += 1;
        if self.front >= self.back { None } else { self.back -= 1; Some(self.back + self.clones * 100) }
    }
}
impl PeekingNext for Wheel {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where F: FnOnce(&Self::Item) -> bool {
        let saved = self.clone();
        if let Some(r) = self.next() {
            if accept(&r) { Some(r) } else { *self = saved; None }
        } else { None }
    }
}
fn enc(x: Option<u64>) -> u64 { x.unwrap_or(90) }
fn wheel() -> Wheel { Wheel { front: 1, back: 4, clones: 0, back_calls: 0 } }
fn main() {
    let mut hit = wheel().rev();
    let mut hit_calls = 0u64;
    let hit_out = hit.peeking_next(|x| { hit_calls += 1; *x == 3 });
    let hit_next = hit.next();
    println!("hit:{}:{}:{}", hit_calls, enc(hit_out), enc(hit_next));

    let mut reject = wheel().rev();
    let mut reject_calls = 0u64;
    let reject_out = reject.peeking_next(|_| { reject_calls += 1; false });
    let reject_next = reject.next();
    println!("reject:{}:{}:{}", reject_calls, enc(reject_out), enc(reject_next));

    let mut empty = Wheel { front: 1, back: 1, clones: 0, back_calls: 0 }.rev();
    let mut empty_calls = 0u64;
    let empty_out = empty.peeking_next(|x| { empty_calls += 1; true });
    let empty_next = empty.next();
    println!("empty:{}:{}:{}", empty_calls, enc(empty_out), enc(empty_next));

    let mut repeat = wheel().rev();
    let first = repeat.peeking_next(|_| false);
    let second = repeat.peeking_next(|x| *x == 103);
    let after = repeat.next();
    println!("repeat:{}:{}:{}", enc(first), enc(second), enc(after));
    let text = "Aé水𐍈";
    let mut chars = text.chars();
    let mut indices = text.char_indices();
    for accept in [false, true, false, true, false, true, false, true, true, false] {
        let mut calls = 0;
        let c = chars.peeking_next(|_| { calls += 1; accept });
        let pair = indices.peeking_next(|_| { calls += 1; accept });
        assert_eq!(c, pair.map(|(_, c)| c));
        let (at, scalar) = pair.map_or((-1, -1), |(i, c)| (i as i64, c as i64));
        let offset = text.len() - chars.as_str().len();
        assert_eq!(offset, indices.offset());
        println!("{accept} {calls} {at} {scalar} {offset}");
    }
}
'''

REAL_WITNESS = r'''
pub struct Wheel { front: u64, back: u64, clones: u64, back_calls: u64 }

fn wheel_step(mut arg0: Wheel) -> Option<u64> {
    if arg0.front >= arg0.back {
        Option<u64>.None
    } else {
        let out = arg0.front
        arg0.front += 1u64
        Option<u64>.Some(out)
    }
}
fn wheel_step_back(mut arg0: Wheel) -> Option<u64> {
    arg0.back_calls += 1u64
    if arg0.front >= arg0.back {
        Option<u64>.None
    } else {
        arg0.back -= 1u64
        Option<u64>.Some(arg0.back + arg0.clones * 100u64)
    }
}

impl BaTrait_std_clone_Clone for Wheel {
    fn clone_op(arg0: Wheel) -> Wheel {
        Wheel { front: arg0.front, back: arg0.back, clones: arg0.clones + 1u64, back_calls: arg0.back_calls }
    }
}

impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn next_back(mut arg0: Self) -> Option<u64> { wheel_step_back(mut arg0) }
    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let remaining = arg1
        while remaining > 0u64 {
            match wheel_step_back(mut arg0) {
                .Some(_) => remaining -= 1u64,
                .None => return Option<u64>.None,
            }
        }
        wheel_step_back(mut arg0)
    }
}

impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.back - arg0.front }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.front < arg0.back {
            out.push(arg0.front)
            arg0.front += 1u64
        }
        out
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.front >= arg0.back { Option<u64>.None } else { Option<u64>.Some(arg0.back - 1u64) }
    }
    fn next(mut arg0: Self) -> Option<u64> { wheel_step(mut arg0) }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.front.saturating_add(arg1)
        if advanced < arg0.back { arg0.front = advanced } else { arg0.front = arg0.back }
        wheel_step(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.back - arg0.front
        (n, Option<u64>.Some(n))
    }
}

fn revwheel() -> Ext_std__iter__Rev<Wheel> {
    Ext_std__iter__Rev<Wheel> { iter: Wheel { front: 1, back: 4, clones: 0, back_calls: 0 } }
}
'''


def installed():
    if not shutil.which("blood") or not shutil.which("rustup"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and rustup")
class RevPeekingNext(unittest.TestCase):
    def test_direct_generic_states_and_clone_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "rev_peeking.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(
                oracle.stdout.strip().splitlines(),
                ["hit:1:3:2", "reject:1:90:103", "empty:0:90:90", "repeat:90:103:102", "back:1", "user:77", "hint:3:3:9"],
            )

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::iter::Rev<I> as PeekingNext>::peeking_next"]["todo"])
            self.assertIsNone(items["rev_next"]["todo"])
            self.assertIsNone(items["rev_back"]["todo"])
            self.assertIsNone(items["user_rev_back"]["todo"])
            self.assertIsNone(items["rev_size_hint_with_item"]["todo"])
            self.assertEqual(items["rev_size_hint"]["todo"], "propagated trait requirement not writable in signature")
            self.assertEqual(items["rev_last"]["todo"], "iterator source std::iter::Rev<I>")

            test = port / "rev_peeking_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
fn revwheel() -> Ext_std__iter__Rev<Wheel> {
    Ext_std__iter__Rev<Wheel> { iter: Wheel { front: 1, back: 4, clones: 0, back_calls: 0 } }
}

test "rev peeking next states" {
    let concrete = revwheel()
    assert wheel_hint(concrete) == ((3, Option<u64>.Some(3)), 9)
    assert reject_then_read(mut concrete) == (Option<u64>.None, Option<u64>.Some(103))
    assert concrete.iter.clones == 1
    assert concrete.iter.back_calls == 1
    assert wheel_back(mut concrete) == Option<u64>.Some(1)

    let hit = revwheel()
    let hit_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut hit, { (x: u64) -> bool => { hit_calls += 1; x == 3 } }) == Option<u64>.Some(3)
    assert hit_calls == 1
    assert rev_next<u64, Wheel>(mut hit) == Option<u64>.Some(2)
    assert hit.iter.clones == 0

    let reject = revwheel()
    let reject_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut reject, { (x: u64) -> bool => { reject_calls += 1; false } }) == Option<u64>.None
    assert reject_calls == 1
    assert reject.iter.back == 4
    assert reject.iter.clones == 1
    assert reject.iter.back_calls == 0
    assert rev_next<u64, Wheel>(mut reject) == Option<u64>.Some(103)

    let empty = Ext_std__iter__Rev<Wheel> { iter: Wheel { front: 1, back: 1, clones: 0, back_calls: 0 } }
    let empty_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut empty, { (x: u64) -> bool => { empty_calls += 1; true } }) == Option<u64>.None
    assert empty_calls == 0
    assert empty.iter.clones == 0
    assert empty.iter.back_calls == 1

    let repeat = revwheel()
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => false }) == Option<u64>.None
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => x == 103 }) == Option<u64>.Some(103)
    assert rev_next<u64, Wheel>(mut repeat) == Option<u64>.Some(102)

    let reverse = revwheel()
    assert rev_back<u64, Wheel>(mut reverse) == Option<u64>.Some(1)
    assert user_rev_back(mut reverse) == Option<u64>.Some(77)
    assert rev_size_hint_with_item<u64, Wheel>(revwheel(), 9) == ((3, Option<u64>.Some(3)), 9)
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])

            negative = port / "clone_negative.blood"
            negative.write_text(
                "namespace baport\n"
                + r'''
test "non clone inner stays conservative" {
    let it = Ext_std__iter__Rev<NoCloneWheel> { iter: NoCloneWheel { front: 1, back: 2 } }
    assert std__iter__Rev_I__peeking_next<u64, NoCloneWheel>(mut it, { (x: u64) -> bool => true }) == Option<u64>.Some(1)
}
'''
            )
            refused = subprocess.run(
                ["blood", "test", negative.name, "--engine", "native", "--db", port / "negative-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("no impl of `baport.BaTrait_std_clone_Clone`", refused.stdout + refused.stderr)
            self.assertIn("executed=0 passed=0 failed=0 skipped=0 refused=1", refused.stdout + refused.stderr)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_rev_peeking_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="rev-peeking-next-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            oracle_lines = oracle_run.stdout.strip().splitlines()
            self.assertEqual(
                oracle_lines[:4],
                ["hit:1:3:2", "reject:1:90:103", "empty:0:90:90", "repeat:90:103:102"],
            )

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::iter::Rev<I> as peeking_take_while::PeekingNext>::peeking_next"]["todo"])

            test = port / "itertools_rev_peeking_next_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
test "itertools rev peeking next state" {
    let hit = revwheel()
    let hit_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut hit, { (x: u64) -> bool => { hit_calls += 1; x == 3 } }) == Option<u64>.Some(3)
    assert hit_calls == 1
    assert BaTrait_std_iter_DoubleEndedIterator.next_back<Wheel>(mut hit.iter) == Option<u64>.Some(2)
    assert hit.iter.clones == 0

    let reject = revwheel()
    let reject_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut reject, { (x: u64) -> bool => { reject_calls += 1; false } }) == Option<u64>.None
    assert reject_calls == 1
    assert reject.iter.back == 4
    assert reject.iter.clones == 1
    assert reject.iter.back_calls == 0
    assert BaTrait_std_iter_DoubleEndedIterator.next_back<Wheel>(mut reject.iter) == Option<u64>.Some(103)

    let empty = Ext_std__iter__Rev<Wheel> { iter: Wheel { front: 1, back: 1, clones: 0, back_calls: 0 } }
    let empty_calls: u64 = 0
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut empty, { (x: u64) -> bool => { empty_calls += 1; true } }) == Option<u64>.None
    assert empty_calls == 0
    assert empty.iter.clones == 0
    assert empty.iter.back_calls == 1

    let repeat = revwheel()
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => false }) == Option<u64>.None
    assert std__iter__Rev_I__peeking_next<u64, Wheel>(mut repeat, { (x: u64) -> bool => x == 103 }) == Option<u64>.Some(103)
    assert BaTrait_std_iter_DoubleEndedIterator.next_back<Wheel>(mut repeat.iter) == Option<u64>.Some(102)
}
'''
            )
            steps = oracle_lines[4:]
            self.assertEqual(len(steps), 10)
            with test.open("a") as out:
                print('test "rejected UTF-8 scalars restore both offsets" {', file=out)
                print('    let chars = ("Aé水𐍈", 0u64)', file=out)
                print('    let indices = Ext_std__str__CharIndices { front_offset: 0u64, iter: chars.clone() }', file=out)
                print('    let calls: u64 = 0', file=out)
                for step in steps:
                    accept, calls, at, scalar, offset = step.split()
                    char = "None" if at == "-1" else f"Some({scalar})"
                    pair = "None" if at == "-1" else f"Some(({at}, {scalar}))"
                    print("    calls = 0", file=out)
                    print(f"    assert std__str__Chars__a__peeking_next(mut chars, "
                          f"{{ (c: u32) -> bool => {{ calls += 1; {accept} }} }}) == Option<u32>.{char}", file=out)
                    print(f"    assert std__str__CharIndices__a__peeking_next(mut indices, "
                          f"{{ (x: (u64, u32)) -> bool => {{ calls += 1; {accept} }} }}) == Option<(u64, u32)>.{pair}", file=out)
                    print(f"    assert calls == {calls}", file=out)
                    print(f"    assert chars.1 == {offset}", file=out)
                    print(f"    assert indices.front_offset == {offset} && indices.iter.1 == {offset}", file=out)
                print("}", file=out)
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
