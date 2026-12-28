"""Compare nested Option take and write-back with Rust."""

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
).group(1)


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


TAKE_MACHINE = r"""
pub struct Mach<T> {
    pub peek: Option<Option<T>>,
}

impl<T> Mach<T> {
    pub fn step(&mut self) -> Option<T> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                self.peek = Some(None);
                None
            }
            None => {
                self.peek = Some(None);
                None
            }
        }
    }
}

pub fn drive_generic(m: &mut Mach<u64>) -> u64 {
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive() -> u64 {
    let mut m: Mach<u64> = Mach { peek: Some(Some(7)) };
    drive_generic(&mut m)
}
"""

ORACLE_MAIN = r"""
fn main() {
    println!("{}", drive());
}
"""

READS_EFFECTS = r"""
pub struct Mach {
    pub peek: Option<Option<u64>>,
    pub tick: u64,
}

impl Mach {
    // Pure arms read the place mid-body: the reads must observe the
    // original state (reconstructed), never the hole. The sibling field
    // tick and the inner stateful counter check ordering and that no
    // effect fires twice.
    pub fn step(&mut self) -> Option<u64> {
        self.tick += 1;
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                let seen = if self.peek.is_some() { 10u64 } else { 20 };
                self.peek = Some(None);
                self.tick += 100;
                Some(seen)
            }
            None => {
                let seen = if self.peek.is_none() { 30u64 } else { 40 };
                self.tick += 1000;
                Some(seen)
            }
        }
    }
}

pub fn drive() -> u64 {
    let mut m = Mach { peek: Some(Some(7)), tick: 0 };
    let mut s = 0u64;
    for _ in 0..5 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s * 100000 + m.tick
}
"""

EFFECTS_ONCE = r"""
pub struct Counting {
    pub calls: u64,
}

impl Counting {
    pub fn nextish(&mut self) -> Option<u64> {
        self.calls += 1;
        if self.calls <= 2 { Some(self.calls * 10) } else { None }
    }
}

pub struct Mach {
    pub peek: Option<Option<u64>>,
    pub inner: Counting,
}

impl Mach {
    pub fn step(&mut self) -> Option<u64> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                let n = self.inner.nextish();
                self.peek = Some(n);
                n
            }
            None => {
                self.peek = Some(None);
                None
            }
        }
    }
}

pub fn drive() -> u64 {
    let mut m = Mach { peek: Some(Some(7)), inner: Counting { calls: 0 } };
    let mut s = 0u64;
    for _ in 0..6 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s * 1000 + m.inner.calls
}
"""

NON_TAKE_BINDING = r"""
pub struct Mach {
    pub peek: Option<Option<u64>>,
}

impl Mach {
    pub fn step(&mut self) -> Option<u64> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(x) => {
                let _ = x;
                None
            }
            None => None,
        }
    }
}
"""

EARLY_RETURN = r"""
pub struct Mach {
    pub peek: Option<Option<u64>>,
}

impl Mach {
    pub fn step(&mut self) -> Option<u64> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                self.peek = Some(None);
                if self.peek.is_some() {
                    return Some(5);
                }
                None
            }
            None => {
                if self.peek.is_none() {
                    return Some(3);
                }
                self.peek = Some(None);
                None
            }
        }
    }
}

pub fn drive() -> u64 {
    let mut m = Mach { peek: Some(Some(7)) };
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive_none() -> u64 {
    let mut m = Mach { peek: None };
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}
"""


ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))
FLATTEN = ITERTOOLS / "src/flatten_ok.rs"


def flatten_fixture():
    # Keep the two original poll bodies without the unrelated size_hint
    # dependency or the fold overrides.
    source = FLATTEN.read_text()
    forward = source[source.index("pub fn flatten_ok"):source.index("    fn fold<")]
    reverse = source[source.index("impl<I, T, E> DoubleEndedIterator"):source.index("    fn rfold<")]
    return "use std::iter::Fuse;\n" + forward + "}\n" + reverse + "}\n" + r"""
#[derive(Clone, Copy)]
pub struct Outer { pub a: u64, pub b: u64 }
#[derive(Clone, Copy)]
pub struct Inner { pub a: u64, pub b: u64 }

impl Iterator for Inner {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.a >= self.b { return None; }
        self.a += 1;
        if self.a == 3 { return None; }
        Some(self.a - 1)
    }
}
impl DoubleEndedIterator for Inner {
    fn next_back(&mut self) -> Option<u64> {
        if self.a >= self.b { return None; }
        self.b -= 1;
        if self.b == 2 { return None; }
        Some(self.b)
    }
}
fn row(i: u64) -> Option<Result<Inner, u64>> {
    if i == 5 { return None; }
    if i == 1 || i == 2 { return Some(Err(i + 100)); }
    Some(Ok(Inner { a: i * 10, b: i * 10 + 4 }))
}
impl Iterator for Outer {
    type Item = Result<Inner, u64>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.a >= self.b { return None; }
        self.a += 1;
        row(self.a - 1)
    }
}
impl DoubleEndedIterator for Outer {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.a >= self.b { return None; }
        self.b -= 1;
        row(self.b)
    }
}
pub fn direct(f: &mut FlattenOk<Outer, Inner, u64>, back: bool) -> Option<Result<u64, u64>> {
    if back { f.next_back() } else { f.next() }
}
pub fn indirect(f: &mut FlattenOk<Outer, Inner, u64>, back: bool) -> Option<Result<u64, u64>> {
    direct(f, back)
}
"""


class MatchMoveOut(unittest.TestCase):
    def translate(self, source, name="probe", *flags):
        tmp = Path(tempfile.mkdtemp(prefix="ba-moveout-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out), *flags],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-moveout-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "moveout_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_take_machine_translates(self):
        out = self.translate(TAKE_MACHINE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Mach::<T>::step"]["todo"])
        self.assertIsNone(items["drive"]["todo"])
        self.assertIsNone(items["drive_generic"]["todo"])

    def test_take_machine_oracle_native(self):
        oracle = self.rust_oracle(TAKE_MACHINE, ORACLE_MAIN).strip()
        # take(7) then three misses: 7,99,99,99.
        self.assertEqual(oracle, "7999999")
        out = self.translate(TAKE_MACHINE)
        self.compare(
            out,
            """
test "moveout oracle" {
    assert(drive() == 7999999)
}
""",
            1,
        )

    def test_generic_direct_invocation(self):
        # The generic body itself is driven directly, not only the
        # concrete specialization: Mach_step with a u64 instantiation.
        out = self.translate(TAKE_MACHINE)
        port = (out / "port.blood").read_text()
        self.assertIn("Mach_T__step", port)
        self.compare(
            out,
            """
test "moveout generic direct" {
    let m: Mach<u64> = Mach<u64> { peek: Option<Option<u64>>.Some(Option<u64>.Some(7)) }
    assert(drive_generic(mut m) == 7999999)
    let steps = 0u64
    match Mach_T__step(mut m) {
        .Some(v) => { steps = v },
        .None => { steps = 99 },
    }
    assert(steps == 99)
}
""",
            1,
        )

    def test_early_return_oracle_native(self):
        # Early returns are exact because every arm restores the place
        # before its body runs: the write-arm return fires with Some(5)
        # and the pure-arm return in the None state observes the original
        # state, never the hole. Rust oracle: 7050505 and 3030303.
        tail = '\nfn main() { println!("{} {}", drive(), drive_none()); }\n'
        oracle = self.rust_oracle(EARLY_RETURN, tail).strip()
        self.assertEqual(oracle, "7050505 3030303")
        out = self.translate(EARLY_RETURN)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Mach::step"]["todo"])
        self.compare(
            out,
            """
test "early return write arm" {
    assert(drive() == 7050505)
}

test "early return pure arm" {
    assert(drive_none() == 3030303)
}
""",
            2,
        )

    def test_reads_observe_original_state(self):
        # Reads of the place inside pure arms must observe the original
        # state, and sibling effects must stay ordered: oracle encodes
        # the sequence 7,10,10,10,10 and tick 405.
        tail = '\nfn main() { println!("{}", drive()); }\n'
        oracle = self.rust_oracle(READS_EFFECTS, tail).strip()
        self.assertEqual(oracle, "71010101000405")
        out = self.translate(READS_EFFECTS)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Mach::step"]["todo"])
        self.compare(
            out,
            """
test "reads observe original state" {
    assert(drive() == 71010101000405)
}
""",
            1,
        )

    def test_effects_fire_exactly_once(self):
        # The stateful inner counter makes a doubled or skipped call
        # observable: the sequence 7,10,10,20,20,99 and exactly 3 calls.
        tail = '\nfn main() { println!("{}", drive()); }\n'
        oracle = self.rust_oracle(EFFECTS_ONCE, tail).strip()
        self.assertEqual(oracle, "71010202099003")
        out = self.translate(EFFECTS_ONCE)
        self.compare(
            out,
            """
test "effects fire exactly once" {
    assert(drive() == 71010202099003)
}
""",
            1,
        )

    def test_owned_option_binding_after_poll(self):
        out = self.translate(r"""
pub struct S<T> { pub slot: Option<Option<T>> }
impl<T> S<T> {
    pub fn next(&mut self, value: Option<T>) -> Option<T> {
        match &mut self.slot {
            Some(item @ Some(_)) => item.take(),
            Some(None) => match pass(value) {
                new @ Some(_) => { self.slot = Some(new); None }
                None => None,
            },
            None => { self.slot = Some(None); value }
        }
    }
}
fn pass<T>(item: Option<T>) -> Option<T> { item }
pub fn run(x: u32) -> u32 {
    let mut s = S { slot: Some(None) };
    let a = s.next(Some(vec![x, 5]));
    let b = s.next(None);
    let c = s.next(None);
    match (a,b,c) { (None, Some(v), None) => v[0] ^ v[1], _ => 0 }
}

pub fn indirect(x: u32) -> u32 { run(x) }
""", "owned", "--verify", "--edges")
        report = json.loads((out / "translation.json").read_text())
        self.assertCountEqual(report["verified_symbols"], ["run", "indirect"])
        self.assertEqual(report["verified_samples"], 64)
        self.compare(out, """
test "generic take moves a vector once" {
    let state = S<Vec<u32>> { slot: .Some(.None) }
    let data: Vec<u32> = [13, 5]
    let first = S_T__next<Vec<u32>>(mut state, move Option<Vec<u32>>.Some(move data))
    assert first.is_none()
    let second = S_T__next<Vec<u32>>(mut state, move Option<Vec<u32>>.None)
    match move second {
        .Some(v) => { assert v.len() == 2 && v[0] == 13 && v[1] == 5 },
        .None => { assert false },
    }
    let last = S_T__next<Vec<u32>>(mut state, move Option<Vec<u32>>.None)
    assert last.is_none()
    assert run(13) == 8
    assert indirect(13) == 8
}
""", 1)

    @unittest.skipUnless(FLATTEN.exists(), "requires itertools checkout")
    def test_bidirectional_cursor_writeback(self):
        source = flatten_fixture()
        port = self.translate(source)
        cases = self.rust_oracle(source, r"""
fn main() {
    for (a, b) in [(0, 0), (0, 1), (0, 4), (1, 4), (0, 7), (4, 7), (5, 7), (2, 6)] {
        for mask in [0, 255, 172, 85, 170, 3, 31, 64] {
            let mut cursor = flatten_ok(Outer { a, b });
            print!("{a} {b} {mask}");
            for step in 0..23 {
                let back = mask & (1 << (step % 8)) != 0;
                let value = match indirect(&mut cursor, back) {
                    None => 0,
                    Some(Err(error)) => error,
                    Some(Ok(item)) => item + 1,
                };
                print!(" {value}");
            }
            println!();
        }
    }
}
""")
        tests = ["""
priv fn observe(move value: Option<std.Result<u64, u64>>) -> u64 {
    match move value {
        .None => 0u64,
        .Some(.Err(e)) => e,
        .Some(.Ok(v)) => 1u64 + v,
    }
}
"""]
        types = "<Outer, u64, Inner, Inner, u64>"
        for line in cases.splitlines():
            a, b, mask, *expected = map(int, line.split())
            tests.append(f'test "cursor {a} {b} {mask}" {{')
            for i in range(4):
                tests.append(f"    let s{i} = flatten_ok{types}(move Outer {{ a: {a}, b: {b} }})")
            for step, value in enumerate(expected):
                back = bool(mask & (1 << (step % 8)))
                method = "FlattenOk_I__T__E__" + ("next_back" if back else "next")
                for call in (
                    f"{method}{types}(mut s0)",
                    f"{method}__Outer_Inner_u64(mut s1)",
                    f"direct(mut s2, {str(back).lower()})",
                    f"indirect(mut s3, {str(back).lower()})",
                ):
                    tests.append(f"    assert observe(move {call}) == {value}")
            tests.append("}")
        self.compare(port, "\n".join(tests), 64)

    @unittest.skipUnless(FLATTEN.exists(), "requires itertools checkout")
    def test_missing_poll_implementation_blocks_callers(self):
        # Force calls through the generic bodies. Copy cursors would
        # specialize and discover the missing method during lowering.
        source = flatten_fixture().replace("#[derive(Clone, Copy)]", "")
        effect = """
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
"""
        for owner in ("Inner", "Outer"):
            for trait in ("Iterator", "DoubleEndedIterator"):
                with self.subTest(owner=owner, trait=trait):
                    start = source.index(f"impl {trait} for {owner}")
                    at = source.index("if self.a >= self.b", start)
                    port = self.translate(source[:at] + effect + source[at:])
                    report = json.loads((port / "translation.json").read_text())
                    reasons = {f["name"]: f["todo"] for f in report["functions"]}
                    self.assertEqual(reasons["direct"], "concrete trait witness")
                    self.assertEqual(reasons["indirect"], "blocked by direct")
                    checked = subprocess.check_output(
                        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
                        cwd=port, text=True, env=blood_env(),
                    )
                    self.assertEqual(json.loads(checked)["diagnostics"], [])

    def test_nested_projection_in_fused_item_is_not_a_signature_head(self):
        port = self.translate("""
pub struct Cursor<I, T: IntoIterator> {
    outer: std::iter::Fuse<I>,
    inner: Option<T::IntoIter>,
}
impl<I, T> Iterator for Cursor<I, T>
where
    I: Iterator<Item = Result<T::IntoIter, u64>>,
    T: IntoIterator<Item = u32>,
{
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        match self.outer.next() {
            Some(Ok(_)) => Some(1),
            Some(Err(_)) => Some(2),
            None => None,
        }
    }
}
impl<I, T> DoubleEndedIterator for Cursor<I, T>
where
    I: DoubleEndedIterator<Item = Result<T::IntoIter, u64>>,
    T: IntoIterator<Item = u32>,
{
    fn next_back(&mut self) -> Option<u32> {
        match self.outer.next_back() {
            Some(Ok(_)) => Some(1),
            Some(Err(_)) => Some(2),
            None => None,
        }
    }
}
""")
        report = json.loads((port / "translation.json").read_text())
        self.assertEqual(len(report["functions"]), 2)
        for item in report["functions"]:
            self.assertEqual(item["todo"], "propagated trait requirement not writable in signature")

    def test_nested_at_binding_preserves_the_shared_variant(self):
        source = r"""
#[derive(Clone)]
pub enum Tag { Empty, Name(String), Index(u32) }
#[derive(Clone)]
pub enum Entry { Value(Tag), Missing }
pub fn label(tag: &Tag) -> String {
    match tag {
        Tag::Name(s) => format!("name={s}"),
        Tag::Index(n) => format!("index={n}"),
        Tag::Empty => String::from("empty"),
    }
}
pub fn describe(entry: &Entry, enabled: bool) -> String {
    match entry {
        Entry::Value(Tag::Empty) => String::from("empty"),
        Entry::Value(t @ Tag::Name(_)) if enabled => label(t),
        Entry::Value(t) => format!("fallback {}", label(t)),
        Entry::Missing => String::from("missing"),
    }
}
pub enum State { Mutable(std::cell::Cell<u32>), Empty }
pub fn interior(pair: &(State, u32)) -> bool {
    match pair { (s @ State::Mutable(_), _) => matches!(s, State::Mutable(_)), _ => false }
}
pub enum Owned { Number(u32), Empty }
impl Drop for Owned { fn drop(&mut self) { println!("dropped"); } }
pub fn destructor(pair: &(Owned, u32)) -> bool {
    match pair { (s @ Owned::Number(_), _) => matches!(s, Owned::Number(_)), _ => false }
}
pub fn restricted(entry: &Entry) -> String {
    match entry {
        Entry::Value(t @ Tag::Index(3)) => label(t),
        _ => String::from("other"),
    }
}
"""
        port = self.translate(source)
        report = json.loads((port / "translation.json").read_text())
        todos = {f["rust"]: f["todo"] for f in report["functions"]}
        for name in ("interior", "destructor", "restricted"):
            self.assertIsNotNone(todos[name])
        self.assertIsNone(todos["describe"])
        oracle = self.rust_oracle(source, r"""
fn main() {
    for entry in [Entry::Missing, Entry::Value(Tag::Empty),
                  Entry::Value(Tag::Index(3)), Entry::Value(Tag::Name("猫".into()))] {
        for enabled in [false, true] {
            println!("{}", describe(&entry, enabled));
        }
    }
}
""").splitlines()
        cases = []
        for entry in (".Missing", ".Value { field0: Tag.Empty }",
                      ".Value { field0: Tag.Index { field0: 3u32 } }",
                      '.Value { field0: Tag.Name { field0: "猫" } }'):
            for enabled in ("false", "true"):
                i = len(cases)
                cases.append(f'''test "nested variant {i}" {{
    let e: Entry = {entry}
    assert describe(e, {enabled}) == "{oracle[i]}"
}}''')
        self.compare(port, "\n".join(cases), len(oracle))

    def test_non_take_binding_refused(self):
        # An arm binding the payload without taking it cannot be
        # reconstructed: the translation is conservatively refused.
        out = self.translate(NON_TAKE_BINDING)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(items["Mach::step"]["todo"])


if __name__ == "__main__":
    unittest.main()
