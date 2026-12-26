import json
import os
import shutil
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

MANIFEST = '''[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[workspace]
'''

CALLERS = r'''

pub fn outer<F: Float>(b: &mut Buffer, x: F) -> &str { b.format(x) }
pub fn outer_finite<F: Float>(b: &mut Buffer, x: F) -> &str { b.format_finite(x) }
pub fn real_f32(b: &mut Buffer, x: f32) -> &str { b.format(x) }
pub fn real_finite_f32(b: &mut Buffer, x: f32) -> &str { b.format_finite(x) }
pub fn nested_f32(b: &mut Buffer, x: f32) -> &str { outer(b, x) }
pub fn nested_finite_f32(b: &mut Buffer, x: f32) -> &str { outer_finite(b, x) }
pub fn real_f64(b: &mut Buffer, x: f64) -> &str { b.format(x) }
pub fn real_finite_f64(b: &mut Buffer, x: f64) -> &str { b.format_finite(x) }
pub fn nested_f64(b: &mut Buffer, x: f64) -> &str { outer(b, x) }
pub fn nested_finite_f64(b: &mut Buffer, x: f64) -> &str { outer_finite(b, x) }
'''


def f32_bits(value):
    return struct.unpack("<I", struct.pack("<f", value))[0]


def f64_bits(value):
    return struct.unpack("<Q", struct.pack("<d", value))[0]


def cases():
    return {
        "f32": [
            ("zero", 0x00000000),
            ("negzero", 0x80000000),
            ("canonical", f32_bits(1.234)),
            ("max", 0x7F7FFFFF),
            ("minpositive", 0x00800000),
            ("subnormal", 0x00000001),
        ],
        "f64": [
            ("zero", 0x0000000000000000),
            ("negzero", 0x8000000000000000),
            ("canonical", f64_bits(1.234)),
            ("max", 0x7FEFFFFFFFFFFFFF),
            ("minpositive", 0x0010000000000000),
            ("subnormal", 0x0000000000000001),
        ],
    }


def nonfinite_cases():
    return {
        "f32": [("nan", 0x7FC00000), ("inf", 0x7F800000), ("neginf", 0xFF800000)],
        "f64": [
            ("nan", 0x7FF8000000000000),
            ("inf", 0x7FF0000000000000),
            ("neginf", 0xFFF0000000000000),
        ],
    }


def rust_float(ty, bits):
    return f"{ty}::from_bits(0x{bits:x})"


def blood_float(ty, bits):
    width = ty[1:]
    return f"{ty}.from_bits({bits}u{width})"


def write_oracle(root, oracle_inputs):
    calls = []
    for ty, values in oracle_inputs.items():
        for label, bits in values:
            calls.append(
                f'println!("{ty}-{label}={{}}", sample::real_{ty}(&mut buf, {rust_float(ty, bits)}));'
            )
    calls.extend([
        'println!("reuse-first={}", sample::real_finite_f64(&mut buf, f64::from_bits(0x%x)));' % f64_bits(1.234),
        'println!("reuse-second={}", sample::real_finite_f64(&mut buf, f64::from_bits(0x0)));',
    ])
    # Both ends of each finite exponent's mantissa range, alternating sign.
    for width, fraction, limit in [(32, 23, 255), (64, 52, 2047)]:
        calls.append(f"""
            for e in 0..{limit}u{width} {{
                for m in [0, (1 << {fraction}) - 1] {{
                    let bits = (e << {fraction}) | m | ((e & 1) << {width - 1});
                    let text = buf.format_finite(f{width}::from_bits(bits));
                    println!("exp{width}-{{bits}}={{text}}");
                }}
            }}
        """)
    oracle = root / "oracle.rs"
    oracle.write_text("fn main() { let mut buf = sample::Buffer::new();\n" + "\n".join(calls) + "\n}")
    rustc = ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021"]
    subprocess.run(
        [*rustc, oracle, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "oracle"],
        check=True, capture_output=True, text=True, timeout=300,
    )
    output = subprocess.check_output([root / "oracle"], text=True, timeout=60)
    return dict(line.split("=", 1) for line in output.strip().splitlines())


def byte_lines(buffer, expected):
    lines = []
    for index in range(24):
        byte = expected[index] if index < len(expected) else None
        if byte is None:
            lines.append(f"    assert {buffer}.bytes[{index}].is_none()")
        else:
            lines.append(f"    assert {buffer}.bytes[{index}] == Option<u8>.Some({byte}u8)")
    return lines


def fresh_expectation(text):
    return list(text.encode("ascii")) + [None] * (24 - len(text))


def reused_expectation(first, second):
    expected = list(first.encode("ascii")) + [None] * (24 - len(first))
    replacement = second.encode("ascii")
    expected[:len(replacement)] = replacement
    return expected


def blood_assertions(oracle):
    lines = []
    for ty in ("f32", "f64"):
        canonical = oracle[f"{ty}-canonical"]
        forms = [
            f"real_{ty}",
            f"real_finite_{ty}",
            f"nested_{ty}",
            f"nested_finite_{ty}",
            f"buffer__Buffer_format__{ty}",
            f"buffer__Buffer_format_finite__{ty}",
            f"outer__{ty}",
            f"outer_finite__{ty}",
            f"buffer__Buffer_format<{ty}>",
            f"buffer__Buffer_format_finite<{ty}>",
            f"outer<{ty}>",
            f"outer_finite<{ty}>",
        ]
        lines.append(f'test "ryu {ty} format and finite specializations" {{')
        canonical_bits = dict(cases()[ty])["canonical"]
        argument = blood_float(ty, canonical_bits)
        for slot, name in enumerate(forms):
            lines.append(f"    let b{slot} = buffer__Buffer_new()")
            lines.append(f'    assert {name}(mut b{slot}, {argument}) == "{canonical}"')
            lines.extend(byte_lines(f"b{slot}", fresh_expectation(canonical)))
        lines.append("}")

        lines.append(f'test "ryu {ty} finite edge inputs" {{')
        for label, bits in cases()[ty]:
            text = oracle[f"{ty}-{label}"]
            argument = blood_float(ty, bits)
            lines.append(f"    let edge{label} = buffer__Buffer_new()")
            lines.append(f'    assert real_finite_{ty}(mut edge{label}, {argument}) == "{text}"')
            lines.append(f'    assert buffer__Buffer_format_finite<{ty}>(mut edge{label}, {argument}) == "{text}"')
            lines.extend(byte_lines(f"edge{label}", fresh_expectation(text)))
        lines.append("}")

        lines.append(f'test "ryu {ty} nonfinite dispatch leaves buffer unwritten" {{')
        for label, bits in nonfinite_cases()[ty]:
            text = oracle[f"{ty}-{label}"]
            argument = blood_float(ty, bits)
            lines.append(f"    let nf{label} = buffer__Buffer_new()")
            lines.append(f'    assert real_{ty}(mut nf{label}, {argument}) == "{text}"')
            lines.append(f'    assert buffer__Buffer_format<{ty}>(mut nf{label}, {argument}) == "{text}"')
            lines.extend(byte_lines(f"nf{label}", [None] * 24))
        lines.append("}")

    first = oracle["reuse-first"]
    second = oracle["reuse-second"]
    lines.append('test "ryu reused buffer preserves stale suffix" {')
    lines.append("    let reuse = buffer__Buffer_new()")
    lines.append(f'    assert real_finite_f64(mut reuse, {blood_float("f64", f64_bits(1.234))}) == "{first}"')
    lines.append(f'    assert real_finite_f64(mut reuse, 0.0f64) == "{second}"')
    lines.extend(byte_lines("reuse", reused_expectation(first, second)))
    lines.append('    assert real_f64(mut reuse, f64.from_bits(0x7ff8000000000000u64)) == "NaN"')
    lines.extend(byte_lines("reuse", reused_expectation(first, second)))
    lines.append("}")
    return "\n".join(lines) + "\n"


def exponent_tests(oracle):
    for width, count in [(32, 510), (64, 4094)]:
        prefix = f"exp{width}-"
        samples = [
            f'({key.removeprefix(prefix)}u{width}, "{value}")'
            for key, value in oracle.items() if key.startswith(prefix)
        ]
        assert len(samples) == count
        for start in range(0, count, 128):
            batch = samples[start:start + 128]
            yield f"""
test "ryu f{width} finite exponents starting at {start // 2}" {{
    let buf = buffer__Buffer_new()
    let cases: [(u{width}, str); {len(batch)}] = [{", ".join(batch)}]
    for item in cases {{
        let x = f{width}.from_bits(item.0)
        assert buffer__Buffer_format_finite<f{width}>(mut buf, x) == item.1
        assert buffer__Buffer_format<f{width}>(mut buf, x) == item.1
    }}
}}
"""


def run_check(port, root):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    result = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", str(root / "check-db")],
        cwd=port, env=env, capture_output=True, text=True, timeout=600,
    )
    report = json.loads(result.stdout) if result.stdout else {}
    return env, result, report


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RyuSpecializations(unittest.TestCase):
    def test_pinned_f32_f64_specializations_and_direct_generics(self):
        checkout = Path(os.environ.get("RYU_CHECKOUT", Path(__file__).resolve().parents[2] / "clones/ryu"))
        if not (checkout / "Cargo.toml").exists():
            self.skipTest("pinned ryu checkout unavailable")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copytree(checkout / "src", root / "src")
            with (root / "src/lib.rs").open("a") as file:
                file.write(CALLERS)
            (root / "Cargo.toml").write_text(MANIFEST)

            rustc = ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021"]
            subprocess.run(
                [*rustc, "--crate-name", "sample", "--crate-type=rlib", root / "src/lib.rs", "-o", root / "libsample.rlib"],
                check=True, capture_output=True, text=True, timeout=300,
            )
            oracle_inputs = {ty: values + nonfinite_cases()[ty] for ty, values in cases().items()}
            oracle = write_oracle(root, oracle_inputs)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "buffer__Buffer_format",
                "buffer__Buffer_format_finite",
                "outer",
                "outer_finite",
                "real_f32",
                "real_finite_f32",
                "nested_f32",
                "nested_finite_f32",
                "real_f64",
                "real_finite_f64",
                "nested_f64",
                "nested_finite_f64",
            ]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            for name in [
                "f32_write_to_ryu_buffer",
                "f64_write_to_ryu_buffer",
                "format32",
                "format64",
                "write_exponent3",
                "write_exponent2",
                "write_mantissa_long",
                "write_mantissa",
            ]:
                self.assertIsNone(functions[name]["todo"], functions[name])

            blood = (port / "port.blood").read_text()
            self.assertIn(
                "fn write_to_ryu_buffer(move arg0: Self, mut arg1: [Option<u8>], baCursor1: i64) -> u64",
                blood,
            )
            self.assertNotIn("mut baCursor1: i64", blood)
            with (port / "port.blood").open("a") as file:
                file.write(blood_assertions(oracle))
                file.writelines(exponent_tests(oracle))

            env, check, check_report = run_check(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "native-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=43 passed=43 failed=0 skipped=0 refused=0", output, output[-3000:])


if __name__ == "__main__":
    unittest.main()
