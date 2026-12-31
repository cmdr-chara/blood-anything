"""Direct semantics and conservative negatives for itertools tuple adapters."""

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
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))

LIB_RS = r'''
use itertools::Itertools;
use std::collections::VecDeque;

#[derive(Copy, Clone)]
pub struct Point {
    pub x: i16,
    pub y: i16,
}

pub fn windows(values: &[u32]) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| (*a, *b)).collect()
}

pub fn reassigned_slice<'a>(mut values: &'a [u32], other: &'a [u32]) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| {
        values = other;
        (*a, *b)
    }).collect()
}

pub fn sorted_points(values: &[Point]) -> bool {
    values
        .iter()
        .tuple_windows()
        .all(|(a, b)| if a.y == b.y { a.x < b.x } else { a.y < b.y })
}

pub fn triples_negative(values: &[u32]) -> Vec<(u32, u32, u32)> {
    values.iter().tuple_windows().map(|(a, b, c)| (*a, *b, *c)).collect()
}

pub fn generic_negative<T: Copy + PartialOrd>(values: &[T]) -> bool {
    values.iter().tuple_windows().all(|(a, b)| a <= b)
}

pub fn strings_negative(values: &[String]) -> usize {
    values.iter().tuple_windows::<(&String, &String)>().count()
}

pub fn vecdeque_negative(values: &VecDeque<u32>) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| (*a, *b)).collect()
}
'''


BUFFER_FIXTURE = r'''
pub trait Slots {
    type Val;
    type Storage: AsRef<[Option<Self::Val>]>;
}
pub fn filled<S: Slots>(s: &S::Storage) -> usize {
    let a = s.as_ref();
    a.iter().position(|x| x.is_none()).unwrap_or(a.len())
}
pub fn forward<S: Slots>(s: &S::Storage) -> usize {
    filled::<S>(s)
}
pub struct Row;
impl Slots for Row {
    type Val = u8;
    type Storage = [Option<u8>; 3];
}
pub fn concrete(s: &[Option<u8>; 3]) -> usize {
    filled::<Row>(s)
}
pub fn capture<S: Slots>(s: &S::Storage, flag: &mut bool) -> Option<usize> {
    s.as_ref().iter().position(|x| { *flag = true; x.is_none() })
}
pub trait Other {
    type Val;
    type Storage: AsMut<[Option<Self::Val>]>;
}
pub fn write<S: Other>(s: &mut S::Storage) -> usize {
    let a = s.as_mut();
    a.len()
}
impl Other for Row {
    type Val = u8;
    type Storage = [Option<u8>; 3];
}
pub fn pop<S: Other>(s: &mut S::Storage, at: &mut usize) -> Option<S::Val> {
    let a = s.as_mut();
    if let Some(ref mut slot) = a.get_mut(*at) {
        *at += 1;
        slot.take()
    } else { None }
}
pub fn pop_again<S: Other>(s: &mut S::Storage, at: &mut usize) -> Option<S::Val> {
    pop::<S>(s, at)
}
pub fn pop_row(s: &mut [Option<u8>; 3], at: &mut usize) -> Option<u8> {
    pop::<Row>(s, at)
}
pub fn duplicate<S: Other>(s: &mut S::Storage) -> Option<S::Val> {
    let a = s.as_mut();
    if let Some(ref mut slot) = a.get_mut(0) {
        let _ = slot.take();
        slot.take()
    } else { None }
}
pub fn alias<S: Other>(s: &mut S::Storage) -> Option<S::Val> {
    let a = s.as_mut();
    if let Some(ref mut slot) = a.get_mut(0) {
        slot.take()
    } else { a[1].take() }
}
'''


BUFFER_IMPL = r'''namespace baport

struct Four { a: u8, b: u8, c: u8, d: u8 }
struct Storage { cells: Vec<Option<u8>>, calls: u64 }

impl BaOptionSliceMut<u8> for Storage {
    fn take_at(mut arg0: Self, at: u64) -> Option<Option<u8>> {
        arg0.calls += 1
        if at >= arg0.cells.len() - 1 { return .None }
        .Some(std.mem.replace(mut arg0.cells[at + 1], Option<u8>.None))
    }
}

impl BaOptionSlice<u8> for Storage {
    fn as_ref(arg0: Self) -> [Option<u8>] { arg0.cells[1..] }
}
impl BaTrait_std_default_Default for Storage {
    fn default() -> Self {
        let cells: Vec<Option<u8>> = [.None, .None, .None, .None]
        Storage { cells: move cells, calls: 0 }
    }
}
impl BaTrait_tuple_impl_TupleCollect<u8, Storage> for Four {
    fn buffer_default() -> Storage { BaTrait_std_default_Default.default<Storage>() }
    fn buffer_len(arg0: Storage) -> u64 { buffer_len<u8, Storage, Four>(arg0) }
    fn num_items() -> u64 { 4 }
    fn left_shift_push(mut arg0: Self, move arg1: u8) {
        arg0.a = arg0.b
        arg0.b = arg0.c
        arg0.c = arg0.d
        arg0.d = arg1
    }
}
'''


BUFFER_ORACLE = r'''
pub fn probe() {
    type Four = (u8, u8, u8, u8);
    for mask in 0..8 {
        let cells = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some(i as u8));
        let mut it = TupleBuffer::<Four>::new(cells);
        for _ in 0..5 {
            let (lo, hi) = it.size_hint();
            let before = it.cur;
            let length = Four::buffer_len(&it.buf);
            let next = it.next().unwrap_or(255);
            let cells = it.buf.map(|v| v.unwrap_or(255));
            println!("{} {} {} {} {} {} {} {} {} {}", mask, before, length, lo, hi.unwrap(),
                     next, it.cur, cells[0], cells[1], cells[2]);
        }
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (ITERTOOLS / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the itertools checkout")
class ItertoolsTupleWindows(unittest.TestCase):
    def test_tuple_windows_order_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="windowprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(r'''
fn point(x: i16, y: i16) -> windowprobe::Point {
    windowprobe::Point { x, y }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}tuple windows\u{22} {{");
    for (case, values) in [
        vec![],
        vec![7u32],
        vec![1u32, 2, 4],
        vec![9u32, 3, 5, 8],
    ].iter().enumerate() {
        let output = windowprobe::windows(values);
        println!("    let input{case}: Vec<u32> = [{}]", values.iter().map(|v| format!("{v}u32")).collect::<Vec<_>>().join(", "));
        println!("    let out{case} = windows(input{case}[..])");
        println!("    assert out{case}.len() == {}", output.len());
        for (index, (left, right)) in output.iter().enumerate() {
            println!("    assert out{case}[{index}].0 == {left}u32");
            println!("    assert out{case}[{index}].1 == {right}u32");
        }
    }
    let original = vec![1u32, 2, 3, 4];
    let replacement = vec![9u32];
    let reassigned = windowprobe::reassigned_slice(&original, &replacement);
    println!("    let original: Vec<u32> = [1u32, 2u32, 3u32, 4u32]");
    println!("    let replacement: Vec<u32> = [9u32]");
    println!("    let reassigned = reassigned_slice(original[..], replacement[..])");
    println!("    assert reassigned.len() == {}", reassigned.len());
    for (index, (left, right)) in reassigned.iter().enumerate() {
        println!("    assert reassigned[{}].0 == {}u32", index, left);
        println!("    assert reassigned[{}].1 == {}u32", index, right);
    }
    for (case, values) in [
        vec![point(-1, -1), point(0, -1), point(1, -1), point(-1, 0)],
        vec![point(0, -1), point(-1, -1)],
        vec![point(1, 0), point(-1, 1)],
        vec![point(4, 2)],
    ].iter().enumerate() {
        let expected = windowprobe::sorted_points(values);
        println!("    let points{case}: Vec<Point> = [{}]", values.iter().map(|p| format!("Point {{ x: {}i16, y: {}i16 }}", p.x, p.y)).collect::<Vec<_>>().join(", "));
        println!("    assert sorted_points(points{case}[..]) == {expected}");
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["windows"]["todo"], items["windows"]["todo"])
            self.assertIsNone(items["sorted_points"]["todo"], items["sorted_points"]["todo"])
            self.assertIsNone(items["reassigned_slice"]["todo"], items["reassigned_slice"]["todo"])
            self.assertEqual(items["triples_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["generic_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["strings_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["vecdeque_negative"]["todo"], "tuple windows receiver")

            (port / "window_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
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
                ["blood", "test", "window_test.blood", "--engine", "native", "--db", root / "native.db"],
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


    def check_buffer(self, root, source, tests, count):
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
        (port / "buffer_test.blood").write_text(tests)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        for args in (["check"], ["test", "buffer_test.blood", "--engine", "native"]):
            run = subprocess.run(
                ["blood", *args, "--db", root / (args[0] + ".db")],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", run.stdout)
        return json.loads((port / "translation.json").read_text())

    def test_partial_tuple_buffer(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            src = ITERTOOLS / "src"
            # The in-module probe also covers holes and the state after None.
            (root / "tuple_impl.rs").write_text((src / "tuple_impl.rs").read_text() + BUFFER_ORACLE)
            (root / "main.rs").write_text(
                f'#[macro_use] #[path={json.dumps(str(src / "impl_macros.rs"))}] mod impl_macros;\n'
                f'#[path={json.dumps(str(src / "size_hint.rs"))}] mod size_hint;\n'
                'mod tuple_impl; fn main() { tuple_impl::probe(); }'
            )
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings",
                 root / "main.rs", "-o", root / "oracle"], check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 40)
            tests = [BUFFER_IMPL]
            for step, row in enumerate(rows):
                mask, cur, length, lo, hi, value, after, *remaining = map(int, row.split())
                cells = [f".Some({i})" if i >= cur and mask & (1 << i) else ".None" for i in range(3)]
                # A leading sentinel outside AsRef's view catches reads from the owner.
                tests.extend([
                    f'test "buffer step {step}" {{',
                    f"    let data: Vec<Option<u8>> = [.None, {', '.join(cells)}]",
                    "    let buf = Storage { cells: move data, calls: 0 }",
                    f"    assert buffer_len<u8, Storage, Four>(buf) == {length}",
                    f"    let it = TupleBuffer<Four, Storage> {{ cur: {cur}, buf: move buf }}",
                    "    let hint = tuple_impl__TupleBuffer_T__size_hint<u8, Storage, Four>(it)",
                    f"    assert hint.0 == {lo} && hint.1 == Option<u64>.Some({hi})",
                    "    let got = tuple_impl__TupleBuffer_T__next<u8, Storage, Four>(mut it)",
                    f"    assert got.unwrap_or(255u8) == {value}u8",
                    f"    assert it.cur == {after} && it.buf.calls == 1 && it.buf.cells[0].is_none()",
                ])
                for index, slot in enumerate(remaining, 1):
                    tests.append(f"    assert it.buf.cells[{index}].unwrap_or(255u8) == {slot}u8")
                tests.append("}")
            report = self.check_buffer(root, ITERTOOLS / "Cargo.toml", "\n".join(tests), len(rows))
            items = {item["name"]: item for item in report["functions"]}
            circular = items["tuple_impl__CircularTupleWindows_I__T__next"]
            self.assertIsNone(circular["todo"], circular)
            self.assertEqual(circular["mut_params"], [0])

    def test_buffer_forwarding_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "slots.rs"
            source.write_text(BUFFER_FIXTURE)
            main = root / "main.rs"
            main.write_text(BUFFER_FIXTURE + '''
fn main() {
    let mut data = [Some(7), None, Some(9)];
    println!("{} {}", forward::<Row>(&data), concrete(&data));
    let mut at = 0;
    for _ in 0..4 {
        let next = pop_again::<Row>(&mut data, &mut at);
        println!("{} {}", next.unwrap_or(255), at);
    }
}
''')
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", main, "-o", root / "oracle"],
                check=True,
            )
            readings = subprocess.check_output([root / "oracle"], text=True).splitlines()
            generic, concrete = readings[0].split()
            polls = []
            for line in readings[1:]:
                value, at = line.split()
                polls.extend([
                    f"    assert pop_again<u8, [Option<u8>; 3], Row>(mut data, mut pos).unwrap_or(255u8) == {value}u8",
                    f"    assert pop_row(mut copy, mut cursor).unwrap_or(255u8) == {value}u8",
                    f"    assert pos == {at} && cursor == {at}",
                ])
            steps = "\n".join(polls)
            report = self.check_buffer(root, source, f'''namespace baport
impl BaOptionSlice<u8> for [Option<u8>; 3] {{
    fn as_ref(arg0: Self) -> [Option<u8>] {{ arg0[..] }}
}}
impl BaOptionSliceMut<u8> for [Option<u8>; 3] {{
    fn take_at(mut arg0: Self, at: u64) -> Option<Option<u8>> {{
        if at >= arg0.len() {{ return .None }}
        .Some(std.mem.replace(mut arg0[at], Option<u8>.None))
    }}
}}
test "generic and specialized" {{
    let data: [Option<u8>; 3] = [.Some(7), .None, .Some(9)]
    assert forward<u8, [Option<u8>; 3], Row>(data) == {generic}
    assert concrete(data) == {concrete}
    assert filled__Row(data) == {concrete}
    let copy: [Option<u8>; 3] = data
    let cursor: u64 = 0
    let pos: u64 = 0
{steps}
    assert data[0].is_none() && data[2].is_none() && copy[0].is_none() && copy[2].is_none()
}}
''', 1)
            items = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(items["capture"], "position item")
            for rejected in ("write", "duplicate", "alias"):
                self.assertIsNotNone(items[rejected])


if __name__ == "__main__":
    unittest.main()
