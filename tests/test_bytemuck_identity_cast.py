import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed
from test_quicksort3_rand_range import blood_test


SOURCE = r"""
pub fn byte_view(xs: &[u8]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn byte_copy(xs: &[u8]) -> Vec<u8> { bytemuck::cast_slice(xs).to_owned() }
pub fn byte_len_plus(xs: &[u8], extra: usize) -> usize {
    bytemuck::cast_slice::<u8, u8>(xs).len() + extra
}
pub fn wide_view(xs: &[u16]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn ordered<'a>(xs: &'a [u32], trace: &mut u32) -> &'a [u8] {
    bytemuck::cast_slice({ *trace += 1; xs })
}
pub fn double(xs: &[f64]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn words(xs: &[u64]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn copy_pod<T: bytemuck::Pod>(xs: &[T]) -> Vec<u8> {
    bytemuck::cast_slice(xs).to_owned()
}
pub fn copy_words(xs: &[u16]) -> Vec<u8> { bytemuck::cast_slice(xs).to_vec() }
pub fn rgb(xs: &[u8]) -> [f32; 3] { bytemuck::pod_read_unaligned(xs) }
pub fn word(xs: &[u8]) -> u32 { bytemuck::pod_read_unaligned(xs) }
pub fn truncated(mut xs: Vec<u16>, len: usize) -> Vec<u8> {
    xs.truncate(len);
    match bytemuck::allocation::try_cast_vec(xs) {
        Ok(bytes) => bytes,
        Err((_, raw)) => bytemuck::cast_slice(&raw).to_owned(),
    }
}
pub fn chosen<'a>(wide: bool, a: &'a [u8], b: &'a [u16], trace: &mut u32) -> &'a [u8] {
    match wide {
        true => bytemuck::cast_slice({ *trace += 2; b }),
        false => bytemuck::cast_slice({ *trace += 1; a }),
    }
}
"""

NEGATIVE = r"""
pub fn regroup(xs: &[u16]) -> &[u32] { bytemuck::cast_slice(xs) }
pub fn non_tail(xs: &[u16]) -> usize { bytemuck::cast_slice::<u16, u8>(xs).len() }
pub fn signed_view(xs: &[i8]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn borrowed<T: bytemuck::Pod>(xs: &[T]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn arbitrary<T: bytemuck::Pod>(xs: &[u8]) -> T { bytemuck::pod_read_unaligned(xs) }
pub fn other_source(xs: Vec<u16>, ys: Vec<u16>) -> Vec<u8> {
    match bytemuck::allocation::try_cast_vec(xs) {
        Ok(bytes) => bytes,
        Err((_, _raw)) => bytemuck::cast_slice(&ys).to_owned(),
    }
}
pub fn observable(xs: Vec<u16>, trace: &mut usize) -> Vec<u8> {
    match bytemuck::allocation::try_cast_vec(xs) {
        Ok(bytes) => bytes,
        Err((_, raw)) => { *trace += 1; bytemuck::cast_slice(&raw).to_owned() },
    }
}
pub fn size_of_choice(a: &[u16], b: &[u32], wide: bool) -> usize {
    let view: &[u8] = match wide {
        true => bytemuck::cast_slice(b),
        false => bytemuck::cast_slice(a),
    };
    view.len()
}
"""

ORACLE = r"""
use podbytes::*;

fn print_assertions(call: &str, values: &[u8]) {
    println!("    let result = {call}");
    println!("    assert result.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert result[{index}u64] == {value}u8");
    }
}

fn main() {
    let input = [0u8, 1, 127, 128, 255];
    println!("namespace baport");
    for (name, expected) in [
        ("copy_pod<u16>([513u16, 65535u16])", copy_pod(&[513u16, 65535])),
        ("copy_pod<i16>([-5i16, 9i16])", copy_pod(&[-5i16, 9])),
        ("copy_pod<f32>([f32.from_bits(2143289345u32), -0.0f32])",
         copy_pod(&[f32::from_bits(0x7fc00001), -0.0])),
        ("copy_pod<u8>([])", copy_pod::<u8>(&[])),
        ("copy_words([511u16, 2u16])", copy_words(&[511, 2])),
    ] {
        println!("test \"copy {name}\" {{");
        print_assertions(name, &expected);
        println!("}}");
    }
    let bytes = [99u8, 1, 0, 192, 127, 0, 0, 0, 128, 0, 0, 128, 63];
    println!("test \"unaligned RGB and integer\" {{");
    println!("    let data: [u8; 13] = {bytes:?}");
    println!("    let channels = rgb(data[1..])");
    for (i, channel) in rgb(&bytes[1..]).into_iter().enumerate() {
        println!("    assert channels[{i}].to_bits() == {}u32", channel.to_bits());
    }
    println!("    assert word(data[1..5]) == {}u32", word(&bytes[1..5]));
    println!("}}");
    for len in [0usize, 2, 5] {
        println!("test \"vector length {len}\" {{");
        print_assertions(&format!("truncated([513u16, 5u16, 7u16], {len}u64)"),
                         &truncated(vec![513, 5, 7], len));
        println!("}}");
    }
    println!("test \"pod byte identity cast\" {{");
    print_assertions("byte_view([0u8, 1u8, 127u8, 128u8, 255u8])", byte_view(&input));
    println!("}}");
    println!("test \"pod byte identity copy\" {{");
    print_assertions("byte_copy([0u8, 1u8, 127u8, 128u8, 255u8])", &byte_copy(&input));
    println!("}}");
    println!("test \"pod byte identity length\" {{");
    println!("    assert byte_len_plus([0u8, 1u8, 127u8, 128u8, 255u8], 2u64) == {}u64", byte_len_plus(&input, 2));
    println!("}}");
    println!("test \"wide samples\" {{");
    print_assertions("wide_view([1u16, 513u16, 65535u16])", wide_view(&[1, 513, 65535]));
    println!("}}");
    println!("test \"snapshot evaluates its input once\" {{");
    println!("    let trace = 6u32");
    let mut trace = 6;
    print_assertions("ordered([305419896u32, 0u32], mut trace)", ordered(&[0x12345678, 0], &mut trace));
    println!("    assert trace == {trace}u32");
    println!("}}");
    println!("test \"double bits\" {{");
    print_assertions("double([f64.from_bits(9221120237041090561u64)])",
                     double(&[f64::from_bits(0x7ff8000000000001)]));
    println!("}}");
    println!("test \"wide words\" {{");
    print_assertions("words([18364758544493064720u64])", words(&[0xfedcba9876543210]));
    println!("}}");
    for wide in [false, true] {
        let mut trace = 0;
        println!("test \"byte selection {wide}\" {{");
        println!("    let trace = 0u32");
        print_assertions(&format!("chosen({wide}, [3u8], [513u16, 5u16], mut trace)"),
                         chosen(wide, &[3], &[513, 5], &mut trace));
        println!("    assert trace == {trace}u32");
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BytemuckIdentityCast(unittest.TestCase):
    def translate(self, source, *, local_dependency=False):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        port = root / "port"
        dependency = '{ version = "=1.25.2", features = ["extern_crate_alloc"] }'
        if local_dependency:
            dependency = '{ path = "local" }'
            local = root / "local"
            (local / "src").mkdir(parents=True)
            (local / "Cargo.toml").write_text(
                '[package]\nname = "bytemuck"\nversion = "1.25.2"\nedition = "2024"\n'
            )
            (local / "src/lib.rs").write_text(
                'pub fn cast_slice<A, B>(_: &[A]) -> &[B] { &[] }'
            )
        (root / "Cargo.toml").write_text(f"""[package]
name = "podbytes"
version = "0.1.0"
edition = "2024"

[dependencies]
bytemuck = {dependency}
""")
        (root / "src").mkdir()
        (root / "src/lib.rs").write_text(source)
        subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
        return root, port, json.loads((port / "translation.json").read_text())

    def test_identity_byte_cast_matches_rust(self):
        root, port, report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
        (root / "src/main.rs").write_text(ORACLE)
        oracle = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
            cwd=root, capture_output=True, text=True,
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr)
        (port / "pod_test.blood").write_text(oracle.stdout)
        self.check_native(root, port, 18)
        (port / "wrong_length.blood").write_text(
            'namespace baport\ntest "short" { let x = rgb([1u8]) }\n'
            'test "long" { let x = word([1u8, 2u8, 3u8, 4u8, 5u8]) }\n'
        )
        run = blood_test(port, root / "bad", "wrong_length.blood")
        self.assertIn("executed=2 passed=0 failed=2 skipped=0 refused=0", run.stdout + run.stderr)
        self.assertIn("blood trap:", run.stdout + run.stderr)

    def check_native(self, root, port, expected):
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "pod_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            f"picked={expected} executed={expected} passed={expected} failed=0 skipped=0 refused=0",
            output,
        )

    def test_unproven_borrowed_casts_stay_conservative(self):
        _, _, report = self.translate(NEGATIVE)
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["regroup"]["todo"], "unsupported pod byte cast")
        self.assertEqual(items["non_tail"]["todo"], "unsupported pod byte cast")
        self.assertEqual(items["signed_view"]["todo"], "unsupported pod byte cast")
        self.assertTrue(items["size_of_choice"]["todo"])
        self.assertTrue(items["other_source"]["todo"])
        self.assertTrue(items["observable"]["todo"])
        self.assertTrue(items["borrowed"]["todo"])
        self.assertTrue(items["arbitrary"]["todo"])

    def test_same_named_dependency_cannot_claim_the_identity_cast(self):
        root, port, _ = self.translate(
            "pub fn size(xs: &[u8]) -> usize { bytemuck::cast_slice::<u8, u8>(xs).len() }\n"
            "pub fn wide(xs: &[u16]) -> usize { bytemuck::cast_slice::<u16, u8>(xs).len() }",
            local_dependency=True,
        )
        # The local implementation returns an empty slice even on nonempty input.
        (port / "pod_test.blood").write_text(
            'namespace baport\ntest "local cast" { assert size([1u8, 2u8]) == 0u64 }\n'
            'test "local wide cast" { assert wide([17u16]) == 0u64 }\n'
        )
        self.check_native(root, port, 2)


if __name__ == "__main__":
    unittest.main()
