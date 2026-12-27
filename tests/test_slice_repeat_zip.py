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

SOURCE = r'''
pub fn repeated(data: &[u8], count: usize) -> Vec<u8> {
    data.repeat(count)
}

pub fn vec_receiver(input: Vec<u8>, count: usize) -> Vec<u8> {
    input.repeat(count)
}

pub fn repeat_effects(input: &[u8], count: &mut u64) -> (Vec<u8>, u64) {
    let out = ({ *count += 1; input }).repeat({ *count += 1; 2 });
    (out, *count)
}

pub fn zip_repeat(data: &mut [u8], key: &[u8]) {
    let blocks = data.len() / key.len();
    data.iter_mut()
        .zip(key.repeat(blocks))
        .for_each(|(x, k)| *x ^= k);
}

pub fn zip_loop(data: &mut [u8], key: &[u8]) {
    let blocks = data.len() / key.len();
    for (x, k) in data.iter_mut().zip(key.repeat(blocks)) {
        *x ^= k;
    }
}

pub fn zip_iter(data: &mut [u8], key: &[u8]) {
    let blocks = data.len() / key.len();
    data.iter_mut()
        .zip(key.repeat(blocks).iter())
        .for_each(|(x, k)| *x ^= *k);
}

pub fn zip_effects(data: &mut [u8], key: &[u8], count: &mut u64) {
    data.iter_mut()
        .zip(({ *count += 1; key }).repeat({ *count += 1; 2 }))
        .for_each(|(x, k)| *x ^= k);
}

pub fn zip_capture(data: &mut [u8], key: &[u8], weight: u8) {
    let blocks = data.len() / key.len();
    data.iter_mut()
        .zip(key.repeat(blocks))
        .for_each(|(x, k)| *x ^= k.wrapping_add(weight));
}

pub fn zip_mut_capture(data: &mut [u8], key: &[u8]) -> u8 {
    let mut scale = 1u8;
    let blocks = data.len() / key.len();
    data.iter_mut()
        .zip(key.repeat(blocks))
        .for_each(|(x, k)| {
            *x = x.wrapping_add(k.wrapping_mul(scale));
            scale = scale.wrapping_add(1);
        });
    scale
}

pub fn generic<T: Copy>(input: &[T], count: usize) -> Vec<T> {
    input.repeat(count)
}

pub fn generic_caller(input: &[u8], count: usize) -> Vec<u8> {
    generic(input, count)
}

pub fn empty_huge() -> Vec<u8> {
    (&[] as &[u8]).repeat(usize::MAX)
}
'''

NEGATIVE = r'''
#[derive(Copy)]
pub struct Probe(pub u64);

impl Clone for Probe {
    fn clone(&self) -> Self {
        Probe(self.0 + 1)
    }
}

pub fn copy_probe(input: &[Probe], count: usize) -> Vec<Probe> {
    input.repeat(count)
}

pub fn zst_repeat(input: &[()], count: usize) -> Vec<()> {
    input.repeat(count)
}

pub struct Holder {
    pub weight: u8,
}

pub fn zip_projected_capture(data: &mut [u8], key: &[u8], weight: u8) {
    let holder = Holder { weight };
    let blocks = data.len() / key.len();
    data.iter_mut()
        .zip(key.repeat(blocks))
        .for_each(move |(x, k)| *x ^= k.wrapping_add(holder.weight));
}

pub fn zip_move_copy_capture(data: &mut [u8], key: &[u8]) -> u8 {
    let mut scale = 1u8;
    let callback = move |(x, k): (&mut u8, u8)| {
        *x = x.wrapping_add(k.wrapping_mul(scale));
    };
    scale = 2;
    data.iter_mut().zip(key.iter().copied()).for_each(callback);
    scale
}

pub fn zip_early_return(data: &mut [u8], key: &[u8]) {
    data.iter_mut().zip(key.iter()).for_each(|(x, k)| {
        if *x == 0 {
            return;
        }
        *x = x.wrapping_add(*k);
    });
}

pub fn zip_map_effects_left(data: &mut [u8], key: &[u8], count: &mut u64) {
    data.iter_mut()
        .zip(key.iter().map(|k| {
            *count += 1;
            k.wrapping_mul(3)
        }))
        .for_each(|(x, k)| *x = x.wrapping_add(k));
}

pub fn zip_map_effects_right(data: &mut [u8], key: &[u8], count: &mut u64) {
    key.iter()
        .map(|k| {
            *count += 1;
            k.wrapping_mul(3)
        })
        .zip(data.iter_mut())
        .for_each(|(k, x)| *x = x.wrapping_add(k));
}
'''

TRAP = r'''
pub fn byte_overflow() {
    let _ = [1u16].repeat(isize::MAX as usize / std::mem::size_of::<u16>() + 1);
}
'''

ORACLE_MAIN = r'''
fn print_vec(label: &str, values: &[u8]) {
    println!("{} {}", label, values.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
}

fn main() {
    for (data, count) in [(&[][..], 3usize), (&[1u8, 2][..], 0), (&[1u8, 2][..], 3)] {
        print_vec(&format!("repeat{}x{}", data.len(), count), &repeated(data, count));
    }
    print_vec("vec", &vec_receiver(vec![3u8], 2));
    let mut count = 7u64;
    let effect = repeat_effects(&[4u8, 5], &mut count);
    print_vec("effect", &effect.0);
    println!("effectcount {}", effect.1);
    for fun in [zip_repeat as fn(&mut [u8], &[u8]), zip_loop, zip_iter] {
        let mut data = vec![1u8, 2, 3, 4, 5];
        fun(&mut data, &[9u8, 8]);
        print_vec("zip", &data);
    }
    let mut data = vec![1u8, 2, 3];
    let mut count = 3u64;
    zip_effects(&mut data, &[9u8, 8], &mut count);
    print_vec("zipeffect", &data);
    println!("zipcount {}", count);
    let mut data = vec![1u8, 2, 3, 4];
    zip_capture(&mut data, &[9u8, 8], 3);
    print_vec("zipcapture", &data);
    let mut data = vec![1u8, 2, 3];
    let scale = zip_mut_capture(&mut data, &[9u8, 8]);
    print_vec("zipmut", &data);
    println!("zipscale {}", scale);
    print_vec("generic", &generic_caller(&[4u8, 5], 2));
    println!("emptyhuge {}", empty_huge().len());
}
'''

TRAP_MAIN = r'''
fn main() {
    println!("byte {}", std::panic::catch_unwind(byte_overflow).is_err());
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def blood_vec(csv):
    if not csv:
        return "[]"
    return "[" + ",".join(f"{part}u8" for part in csv.split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class SliceRepeatZip(unittest.TestCase):
    def translate(self, source_text, root, name="input.rs"):
        source = root / name
        source.write_text(source_text)
        port = root / "port"
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source, port

    def test_repeat_and_zip_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, port = self.translate(SOURCE, root)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in (
                "repeated", "vec_receiver", "repeat_effects",
                "zip_repeat", "zip_loop", "zip_iter", "zip_effects", "zip_capture", "zip_mut_capture", "generic_caller", "empty_huge",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["generic"]["todo"], "slice repeat element")
            generated = (port / "port.blood").read_text()
            self.assertIn("pub fn generic__u8", generated)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()

            lines = ["namespace baport", "", 'test "slice repeat zip" {']
            zip_case = 0
            for row in rows:
                label, value = row.split(" ", 1)
                if label.startswith("repeat"):
                    rest = label[len("repeat"):]
                    data_len, count = rest.split("x")
                    data = "[1u8,2u8]" if data_len == "2" else "[]"
                    lines.append(f"    assert repeated({data}, {count}u64) == {blood_vec(value)}")
                elif label == "vec":
                    lines.append(f"    assert vec_receiver([3u8], 2u64) == {blood_vec(value)}")
                elif label == "effect":
                    lines.append("    let repeat_count = 7u64")
                    lines.append("    let repeated_effect = repeat_effects([4u8,5u8], mut repeat_count)")
                    lines.append(f"    assert repeated_effect.0 == {blood_vec(value)}")
                elif label == "effectcount":
                    lines.append(f"    assert repeated_effect.1 == {value}u64")
                    lines.append(f"    assert repeat_count == {value}u64")
                elif label == "zip":
                    function = ["zip_repeat", "zip_loop", "zip_iter"][zip_case]
                    zip_case += 1
                    lines.append(f"    let zip_data{zip_case}: Vec<u8> = [1u8,2u8,3u8,4u8,5u8]")
                    lines.append(f"    {function}(mut zip_data{zip_case}, [9u8,8u8])")
                    lines.append(f"    assert zip_data{zip_case} == {blood_vec(value)}")
                elif label == "zipeffect":
                    lines.append("    let effect_data: Vec<u8> = [1u8,2u8,3u8]")
                    lines.append("    let zip_count = 3u64")
                    lines.append("    zip_effects(mut effect_data, [9u8,8u8], mut zip_count)")
                    lines.append(f"    assert effect_data == {blood_vec(value)}")
                elif label == "zipcount":
                    lines.append(f"    assert zip_count == {value}u64")
                elif label == "zipcapture":
                    lines.append("    let capture_data: Vec<u8> = [1u8,2u8,3u8,4u8]")
                    lines.append("    zip_capture(mut capture_data, [9u8,8u8], 3u8)")
                    lines.append(f"    assert capture_data == {blood_vec(value)}")
                elif label == "zipmut":
                    lines.append("    let mut_capture_data: Vec<u8> = [1u8,2u8,3u8]")
                    lines.append("    let zip_scale = zip_mut_capture(mut mut_capture_data, [9u8,8u8])")
                    lines.append(f"    assert mut_capture_data == {blood_vec(value)}")
                elif label == "zipscale":
                    lines.append(f"    assert zip_scale == {value}u8")
                elif label == "generic":
                    lines.append(f"    assert generic__u8([7u8], 3u64) == [7u8,7u8,7u8]")
                    lines.append(f"    assert generic_caller([4u8,5u8], 2u64) == {blood_vec(value)}")
                elif label == "emptyhuge":
                    lines.append("    assert empty_huge() == []")
            lines.append("}")
            test_file = port / "repeat_zip_test.blood"
            test_file.write_text("\n".join(lines) + "\n")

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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test_file.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_byte_overflow_traps_like_rust_before_allocation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(TRAP + TRAP_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stdout + rust.stderr)
            self.assertEqual(rust.stdout.strip(), "byte true")

            _, port = self.translate(TRAP, root)
            test_file = port / "trap_test.blood"
            test_file.write_text('namespace baport\ntest "repeat byte trap" { byte_overflow() }\n')
            trapped = subprocess.run(
                ["blood", "--db", str(root / "trap-db"), "test", "--engine", "native", test_file.name],
                cwd=port,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(trapped.returncode, 0)
            self.assertIn("blood trap: assertion_failed", trapped.stdout + trapped.stderr)
            self.assertIn("byte_overflow", trapped.stdout + trapped.stderr)

    def test_zst_generic_and_capturing_zip_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            negative = root / "negative.rs"
            negative.write_text(NEGATIVE)
            port = root / "negative-port"
            result = subprocess.run([*CLI, negative, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["copy_probe"]["todo"], "slice repeat element")
            self.assertEqual(items["zst_repeat"]["todo"], "slice repeat zst")
            self.assertEqual(items["zip_projected_capture"]["todo"], "zip for_each capture")
            self.assertEqual(items["zip_move_copy_capture"]["todo"], "escaping closure")
            self.assertEqual(items["zip_early_return"]["todo"], "early return from iterator closure")
            self.assertEqual(items["zip_map_effects_left"]["todo"], "zip iterable")
            self.assertEqual(items["zip_map_effects_right"]["todo"], "zip iterable")
