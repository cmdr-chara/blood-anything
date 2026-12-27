import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
#[derive(Clone)]
pub struct Cell {
    pub value: u8,
    pub weight: u32,
}

pub struct MoveOnly {
    pub value: u8,
    pub weight: u32,
}

pub struct Tweak(pub u8);

impl Clone for Tweak {
    fn clone(&self) -> Self { Self(self.0.wrapping_add(1)) }
}

pub fn custom(data: &[Tweak]) -> Vec<Tweak> {
    generic(data)
}

pub fn empty() -> Vec<u8> {
    Vec::from([])
}

pub fn repeated(counter: &mut u8) -> Vec<u8> {
    Vec::from([{ *counter += 1; *counter }; 0])
}

pub fn array_bytes() -> Vec<u8> {
    Vec::from([1u8, 2, 3, 255])
}

pub fn slice_bytes(data: &[u8]) -> Vec<u8> {
    Vec::from(data)
}

pub fn array_cells(x: u8) -> Vec<Cell> {
    Vec::from([
        Cell { value: x, weight: 10 },
        Cell { value: x + 1, weight: 20 },
    ])
}

pub fn slice_cells(data: &[Cell]) -> Vec<Cell> {
    Vec::from(data)
}

pub fn array_move_only(x: u8) -> Vec<MoveOnly> {
    Vec::from([
        MoveOnly { value: x, weight: 30 },
        MoveOnly { value: x + 2, weight: 40 },
    ])
}

pub fn generic<T: Clone>(data: &[T]) -> Vec<T> {
    Vec::from(data)
}

pub fn generic_twice<T: Clone>(data: &[T]) -> (Vec<T>, Vec<T>) {
    (generic(data), Vec::from(data))
}

pub fn caller(data: &[u8]) -> Vec<u8> {
    generic(data)
}

pub fn array_effect(count: &mut u64, x: u8) -> (Vec<u8>, u64) {
    let out = Vec::from({ *count += 1; [x, x + 1] });
    (out, *count)
}

pub fn slice_effect(count: &mut u64, data: &[u8]) -> (Vec<u8>, u64) {
    let out = Vec::from({ *count += 2; data });
    (out, *count)
}
'''

ORACLE_MAIN = r'''
fn bytes(data: &[u8]) -> String {
    let text = data.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    if text.is_empty() { "-".into() } else { text }
}
fn cells(data: &[Cell]) -> String {
    data.iter().map(|x| format!("{}:{}", x.value, x.weight)).collect::<Vec<_>>().join(",")
}
fn move_only(data: &[MoveOnly]) -> String {
    data.iter().map(|x| format!("{}:{}", x.value, x.weight)).collect::<Vec<_>>().join(",")
}
fn main() {
    let mut counter = 0;
    println!("empty {} {} {}", empty().len(), repeated(&mut counter).len(), counter);
    let custom_result = custom(&[Tweak(255), Tweak(7)]);
    println!("custom {} {}", custom_result[0].0, custom_result[1].0);
    println!("array_bytes {}", bytes(&array_bytes()));
    for data in [Vec::<u8>::new(), vec![0u8], vec![9u8, 8, 7, 6]] {
        println!("slice_bytes {}", bytes(&slice_bytes(&data)));
        println!("caller {}", bytes(&caller(&data)));
        let generic_direct: Vec<u8> = generic(&data);
        println!("generic {}", bytes(&generic_direct));
        let twice = generic_twice(&data);
        println!("twice {} {}", bytes(&twice.0), bytes(&twice.1));
    }
    for x in [0u8, 4, 100] {
        println!("array_cells {x} {}", cells(&array_cells(x)));
        println!("array_move {x} {}", move_only(&array_move_only(x)));
        let cells_input = [Cell { value: x, weight: 1 }, Cell { value: x + 3, weight: 2 }];
        println!("slice_cells {x} {}", cells(&slice_cells(&cells_input)));
        let mut count = 7u64;
        let (out, seen) = array_effect(&mut count, x);
        println!("array_effect {x} {} {}", bytes(&out), seen);
        let mut count = 8u64;
        let input = data_oracle(x);
        let (out, seen) = slice_effect(&mut count, &input);
        println!("slice_effect {x} {} {} {}", bytes(&input), bytes(&out), seen);
    }
}
fn data_oracle(x: u8) -> Vec<u8> { vec![x, x.wrapping_add(5)] }
'''

NEGATIVE_SOURCE = r'''
pub struct Effectful {
    pub value: u8,
}

static CLONES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Clone for Effectful {
    fn clone(&self) -> Self {
        CLONES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Effectful { value: self.value }
    }
}

pub fn handwritten_slice(data: &[Effectful]) -> Vec<Effectful> {
    Vec::from(data)
}

pub fn nested<'a>(data: &'a [&'a u8]) -> Vec<&'a u8> {
    Vec::from(data)
}

pub fn heap(data: &[u8]) -> std::collections::BinaryHeap<u8> {
    std::collections::BinaryHeap::from([1u8, 2])
}
'''


def u8_vector(text):
    if not text.strip() or text.strip() == "-":
        return "[]"
    return "[" + ",".join(f"{part}u8" for part in text.strip().split(",")) + "]"


def cell_vector(text, ty):
    if not text.strip():
        return "[]"
    values = []
    for part in text.strip().split(","):
        value, weight = part.split(":")
        values.append(f"{ty} {{ value: {value}u8, weight: {weight}u32 }}")
    return "[" + ",".join(values) + "]"


def cell_assertions(expr, text, prefix):
    parts = [] if text.strip() in ("", "-") else text.strip().split(",")
    lines = [f"    let {prefix} = {expr}", f"    assert {prefix}.len() == {len(parts)}u64"]
    for index, part in enumerate(parts):
        value, weight = part.split(":")
        lines.append(f"    assert {prefix}[{index}].value == {value}u8")
        lines.append(f"    assert {prefix}[{index}].weight == {weight}u32")
    return lines


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class VecSequenceConversion(unittest.TestCase):
    def test_vec_from_array_and_slice_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "convert.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 30)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            lines = ["namespace baport", "", 'test "vec sequence conversion" {']
            for case, row in enumerate(rows):
                parts = row.split()
                tag = parts[0]
                if tag == "empty":
                    lines.append("    let counter = 0u8")
                    lines.append(f"    assert empty().len() == {parts[1]}u64")
                    lines.append(f"    assert repeated(mut counter).len() == {parts[2]}u64")
                    lines.append(f"    assert counter == {parts[3]}u8")
                elif tag == "custom":
                    lines.append("    let input = [Tweak { field0: 255u8 }, Tweak { field0: 7u8 }]")
                    for name, function in [("direct", "generic<Tweak>"), ("through", "custom")]:
                        lines.append(f"    let {name} = {function}(input)")
                        lines.append(f"    assert {name}[0].field0 == {parts[1]}u8")
                        lines.append(f"    assert {name}[1].field0 == {parts[2]}u8")
                elif tag == "array_bytes":
                    lines.append(f"    assert array_bytes() == {u8_vector(parts[1])}")
                elif tag == "slice_bytes":
                    lines.append(f"    assert slice_bytes({u8_vector(parts[1])}) == {u8_vector(parts[1])}")
                elif tag == "caller":
                    lines.append(f"    assert caller({u8_vector(parts[1])}) == {u8_vector(parts[1])}")
                elif tag == "generic":
                    lines.append(f"    assert generic<u8>({u8_vector(parts[1])}) == {u8_vector(parts[1])}")
                    lines.append(f"    assert generic__u8({u8_vector(parts[1])}) == {u8_vector(parts[1])}")
                elif tag == "twice":
                    lines.append(f"    let twice{case} = generic_twice<u8>({u8_vector(parts[1])})")
                    lines.append(f"    assert twice{case}.0 == {u8_vector(parts[1])}")
                    lines.append(f"    assert twice{case}.1 == {u8_vector(parts[2])}")
                elif tag == "array_cells":
                    lines.extend(cell_assertions(f"array_cells({parts[1]}u8)", parts[2], f"cells{case}"))
                elif tag == "array_move":
                    lines.extend(cell_assertions(f"array_move_only({parts[1]}u8)", parts[2], f"moved{case}"))
                elif tag == "slice_cells":
                    lines.append(f"    let input{case} = {cell_vector(parts[2], 'Cell')}")
                    lines.extend(cell_assertions(f"slice_cells(input{case})", parts[2], f"scells{case}"))
                elif tag == "array_effect":
                    lines.append(f"    let acount{case} = 7u64")
                    lines.append(f"    let aout{case} = array_effect(mut acount{case}, {parts[1]}u8)")
                    lines.append(f"    assert aout{case}.0 == {u8_vector(parts[2])}")
                    lines.append(f"    assert aout{case}.1 == {parts[3]}u64")
                    lines.append(f"    assert acount{case} == {parts[3]}u64")
                elif tag == "slice_effect":
                    lines.append(f"    let scount{case} = 8u64")
                    lines.append(f"    let sout{case} = slice_effect(mut scount{case}, {u8_vector(parts[2])})")
                    lines.append(f"    assert sout{case}.0 == {u8_vector(parts[3])}")
                    lines.append(f"    assert sout{case}.1 == {parts[4]}u64")
                    lines.append(f"    assert scount{case} == {parts[4]}u64")
            lines.append("}")
            (port / "convert_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "convert_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout + native.stderr,
            )

    def test_non_sequence_or_effectful_clone_conversions_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNotNone(items["handwritten_slice"]["todo"])
            self.assertIsNotNone(items["nested"]["todo"])
            self.assertIsNotNone(items["heap"]["todo"])
