import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FloatDisplayFormat(unittest.TestCase):
    def test_display_floats_order_and_real_java_float(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "floats.rs"
        source.write_text(r"""
fn digest_text(mut digest: u64, text: String) -> u64 {
    for byte in text.bytes() {
        digest = digest.wrapping_mul(257).wrapping_add(byte as u64);
    }
    digest
}

pub fn probe(x: u64) -> u64 {
    let small = f32::from_bits(x as u32);
    let wide = f64::from_bits(x);
    let mut digest = 0u64;
    digest = digest_text(digest, format!("{}", small));
    digest = digest_text(digest, format!("{}", wide));
    digest = digest_text(digest, format!("{}|{}", small, wide));
    digest = digest_text(digest, pz_java_float(small));
    digest
}

pub fn show32(x: f32) -> String { format!("{x}") }
pub fn show64(x: f64) -> String { format!("{x}") }
pub fn caller32(x: f32) -> String { show32(x) }

fn bump32(trace: &mut u32, digit: u32, value: f32) -> f32 {
    *trace = *trace * 10 + digit;
    value
}

pub fn ordered() -> (String, u32) {
    let mut trace = 0u32;
    let text = format!(
        "{}|{}|{}",
        bump32(&mut trace, 1, 1.5),
        bump32(&mut trace, 2, -0.0),
        bump32(&mut trace, 3, 3.25)
    );
    (text, trace)
}

pub fn reordered() -> (String, u32) {
    let mut trace = 0u32;
    let text = format!(
        "{2}|{0}|{1}|{2}",
        bump32(&mut trace, 1, 1.5),
        bump32(&mut trace, 2, -0.0),
        bump32(&mut trace, 3, 3.25)
    );
    (text, trace)
}

pub fn pz_java_float(v: f32) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let a = v.abs();
    if a != 0.0 && !(1.0e-3..1.0e7).contains(&a) {
        let s = format!("{v:e}");
        let (m, e) = s.split_once('e').unwrap();
        let m = if m.contains('.') { m.to_string() } else { format!("{m}.0") };
        return format!("{m}E{e}");
    }
    let s = format!("{v}");
    if s.contains('.') { s } else { format!("{s}.0") }
}

pub fn debug_float(x: f32) -> String { format!("{x:?}") }
pub fn precision_float(x: f32) -> String { format!("{x:.2}") }
""")
        port = root / "port"
        subprocess.run(
            [*CLI, source, port, "--verify", "--edges", "--count", "256"],
            check=True,
        )
        report = json.loads((port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
        self.assertIn("debug_float", todos)
        self.assertIn("precision_float", todos)
        self.assertNotIn("pz_java_float", todos)
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 256)

        bits32 = [
            0x00000000, 0x80000000, 0x00000001, 0x00000002, 0x007fffff,
            0x00800000, 0x00800001, 0x3eaaaaab, 0x3f800000, 0xbf800000,
            0x3f99999a, 0x402aaaab, 0x4a000001, 0xca000001, 0x2edbe6ff, 0x358637bd, 0x38d1b717,
            0x49742400, 0x4b189680, 0x4cbebc20, 0x60ad78ec, 0x7e967699,
            0x7f7fffff, 0x7f800000, 0xff800000, 0x7fc00000, 0xffc00000,
        ]
        bits64 = [
            0x0000000000000000, 0x8000000000000000, 0x0000000000000001,
            0x000fffffffffffff, 0x0010000000000000, 0x0010000000000001,
            0x3ff0000000000000, 0xbff0000000000000, 0x3ff3333333333333,
            0x3fb999999999999a, 0x3d06849b86a12b9b, 0x4202a05f20000000,
            0x44b52d02c7e14af6, 0x7fefffffffffffff, 0x7ff0000000000000,
            0xfff0000000000000, 0x7ff8000000000000, 0xfff8000000000000,
        ]
        oracle = root / "oracle.rs"
        arr32 = ", ".join(hex(x) for x in bits32)
        arr64 = ", ".join(hex(x) for x in bits64)
        oracle.write_text(
            "fn hex(s: String) -> String { s.bytes().map(|b| format!(\"{:02x}\", b)).collect() }\n"
            "fn main() {\n"
            f"  for bits in [{arr32}] {{ let x = f32::from_bits(bits); println!(\"32 {{}} {{}}\", bits, hex(format!(\"{{}}\", x))); }}\n"
            f"  for bits in [{arr64}] {{ let x = f64::from_bits(bits); println!(\"64 {{}} {{}}\", bits, hex(format!(\"{{}}\", x))); }}\n"
            "}\n"
        )
        subprocess.run(["rustc", oracle, "-o", root / "oracle"], check=True)
        lines = subprocess.check_output([root / "oracle"], text=True).splitlines()

        def blood_string(raw):
            text = bytes.fromhex(raw).decode()
            return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'

        test = [
            "namespace baport",
            'test "float display bit exact" {',
        ]
        for line in lines:
            width, bits, raw = line.split()
            if width == "32":
                test.append(f"    assert show32(f32.from_bits({bits}u32)) == {blood_string(raw)}")
                test.append(f"    assert caller32(f32.from_bits({bits}u32)) == {blood_string(raw)}")
            else:
                test.append(f"    assert show64(f64.from_bits({bits}u64)) == {blood_string(raw)}")
        test += [
            "}",
            'test "float format evaluation order" {',
            "    let a = ordered()",
            '    assert a.0 == "1.5|-0|3.25"',
            "    assert a.1 == 123u32",
            "    let b = reordered()",
            '    assert b.0 == "3.25|1.5|-0|3.25"',
            "    assert b.1 == 123u32",
            '    assert pz_java_float(0.0f32) == "0.0"',
            '    assert pz_java_float(0.2f32) == "0.2"',
            '    assert pz_java_float(1.0f32) == "1.0"',
            '    assert pz_java_float(f32.INFINITY) == "Infinity"',
            '    assert pz_java_float(f32.NEG_INFINITY) == "-Infinity"',
            '    assert pz_java_float(f32.NAN) == "NaN"',
            "}",
        ]
        (port / "float_display_test.blood").write_text("\n".join(test) + "\n")

        env = dict(**__import__("os").environ, BLOOD_NO_VERDICT_CACHE="1")
        check_db = root / "check.db"
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", check_db, "."],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        diagnostics = json.loads(check.stdout)["diagnostics"]
        self.assertEqual(diagnostics, [])

        native_db = root / "native.db"
        native = subprocess.run(
            ["blood", "test", "float_display_test.blood", "--engine", "native", "--db", native_db],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(
            "ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0",
            native.stdout,
        )


if __name__ == "__main__":
    unittest.main()
