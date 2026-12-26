import json
import os
import shutil
import subprocess
import sys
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

FAKE_CORE_MANIFEST = '''[package]
name = "core"
version = "0.1.0"
edition = "2021"
'''

FAKE_CORE_LIB = r'''
pub mod str {
    pub unsafe fn from_utf8_unchecked(_: &[u8]) -> &str { "fake" }
}
pub mod hint {
    pub unsafe fn unreachable_unchecked() -> ! { loop {} }
}
'''

LIB = r'''
use std::mem::MaybeUninit;
use std::str;

pub unsafe fn slice_tail(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = unsafe { buf.get_unchecked(offset..) };
    unsafe { str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn slice_whole(buf: &[MaybeUninit<u8>]) -> &str {
    let written = unsafe { buf.get_unchecked(..) };
    unsafe { str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn checked_tail(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = &buf[offset..];
    unsafe { str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn raw_read(ptr: *const u8) -> u8 {
    unsafe { *ptr }
}

pub unsafe fn write_unchecked(buf: &mut [MaybeUninit<u8>], index: usize) {
    unsafe { buf.get_unchecked_mut(index).write(7) };
}

pub unsafe fn mutable_unchecked_read(buf: &mut [u8], index: usize) -> u8 {
    unsafe { *buf.get_unchecked_mut(index) }
}

pub fn unchecked_len<T>(buf: &[T], offset: usize) -> usize {
    let written = unsafe { buf.get_unchecked(offset..) };
    written.len()
}

pub unsafe fn pure_unsafe() -> u8 {
    1
}

pub unsafe fn closure_conversion(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = unsafe { buf.get_unchecked(offset..) };
    let copy = |byte: u8| byte;
    let _ = copy(1);
    unsafe { str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

fn unchecked_fn() -> unsafe fn(&[u8]) -> &str {
    str::from_utf8_unchecked
}

pub unsafe fn returned_callee(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = unsafe { buf.get_unchecked(offset..) };
    unsafe { unchecked_fn()(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn foreign_cast(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = unsafe { buf.get_unchecked(offset..) };
    let _foreign = &written[0] as *const MaybeUninit<u8>;
    unsafe { str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn homonymous_conversion(buf: &[MaybeUninit<u8>], offset: usize) -> &str {
    let written = unsafe { buf.get_unchecked(offset..) };
    unsafe { core::str::from_utf8_unchecked(&*(written as *const [MaybeUninit<u8>] as *const [u8])) }
}

pub unsafe fn unreachable_only() -> ! {
    unsafe { core::hint::unreachable_unchecked() }
}
'''

MAIN = r'''
use std::mem::MaybeUninit;

fn initialized(bytes: &[u8]) -> Vec<MaybeUninit<u8>> {
    bytes.iter().map(|byte| MaybeUninit::new(*byte)).collect()
}

fn blood_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("Option<u8>.Some({byte}u8)")).collect::<Vec<_>>().join(", ")
}

fn plain_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte}u8")).collect::<Vec<_>>().join(", ")
}

fn blood_text(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_ascii() => out.push(c),
            c => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
        }
    }
    out
}

fn main() {
    println!("test \"validated uninit byte conversion\" {{");
    for (bytes, offset) in [
        (&b"xhello"[..], 2usize),
        (&[104u8, 195, 169][..], 0usize),
        (&b"abc"[..], 3usize),
    ] {
        let buf = initialized(bytes);
        let text = unsafe { probe::slice_tail(&buf, offset) };
        println!(
            "    assert slice_tail([{}], {}u64) == \"{}\"",
            blood_bytes(bytes),
            offset,
            blood_text(text)
        );
    }
    let unicode = &[104u8, 195, 169][..];
    let buf = initialized(unicode);
    let text = unsafe { probe::slice_whole(&buf) };
    println!(
        "    assert slice_whole([{}]) == \"{}\"",
        blood_bytes(unicode),
        blood_text(text)
    );
    let ascii = &b"xworld"[..];
    let buf = initialized(ascii);
    let text = unsafe { probe::checked_tail(&buf, 1) };
    println!(
        "    assert checked_tail([{}], 1u64) == \"{}\"",
        blood_bytes(ascii),
        blood_text(text)
    );
    for (bytes, offset) in [(&b"abcd"[..], 1usize), (&b"a"[..], 1usize)] {
        let len = probe::unchecked_len::<u8>(bytes, offset);
        println!(
            "    assert unchecked_len<u8>([{}], {}u64) == {}u64",
            plain_bytes(bytes),
            offset,
            len
        );
    }
    println!("}}");
}
'''

NEGATIVE = r'''
test "uninitialized input traps" {
    let text = slice_tail([Option<u8>.Some(104u8), Option<u8>.None], 0u64)
    assert text == "h"
}
test "invalid utf8 traps" {
    let text = slice_tail([Option<u8>.Some(255u8)], 0u64)
    assert text == ""
}
test "unchecked range bounds trap" {
    let text = slice_tail([Option<u8>.Some(104u8)], 2u64)
    assert text == "h"
}
'''


def run_blood(port, root, extra_env=None):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    if extra_env:
        env.update(extra_env)
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
        cwd=port, env=env, capture_output=True, text=True, timeout=600,
    )
    if check.returncode == 0:
        report = json.loads(check.stdout)
    else:
        report = {}
    return env, check, report


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UninitUtf8Slice(unittest.TestCase):
    def test_checked_initialized_byte_conversion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            manifest = MANIFEST.replace(
                "[workspace]",
                '[dependencies]\ncore = { path = "fakecore" }\n\n[workspace]',
            )
            (root / "Cargo.toml").write_text(manifest)
            (root / "fakecore/src").mkdir(parents=True)
            (root / "fakecore/Cargo.toml").write_text(FAKE_CORE_MANIFEST)
            (root / "fakecore/src/lib.rs").write_text(FAKE_CORE_LIB)
            (root / "src/lib.rs").write_text(LIB)
            (root / "src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                check=True, capture_output=True, text=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["slice_tail", "slice_whole", "checked_tail", "unchecked_len"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            for name in [
                "raw_read",
                "write_unchecked",
                "mutable_unchecked_read",
                "pure_unsafe",
                "closure_conversion",
                "returned_callee",
                "foreign_cast",
                "homonymous_conversion",
                "unreachable_only",
            ]:
                self.assertEqual(functions[name]["todo"], "unsafe or variadic function", name)

            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root, check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            blood = (port / "port.blood").read_text()
            (port / "port.blood").write_text(blood + oracle)

            env, check, report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(report.get("diagnostics"), [], report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "test-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])

            negative = root / "negative-port"
            shutil.copytree(port, negative)
            with open(negative / "port.blood", "a") as file:
                file.write(NEGATIVE)
            negative_db = root / "negative-db"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(negative_db)],
                cwd=negative, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=4 passed=1 failed=3 skipped=0 refused=0", output, output[-2500:])
            self.assertIn("uninitialized input traps", output)
            self.assertIn("invalid utf8 traps", output)
            self.assertIn("unchecked range bounds trap", output)


def buffer_fixture(trait_public=False, impls=None, extra="", reuse=False):
    if impls is None:
        impls = [("u8", "u8", "[std::mem::MaybeUninit<u8>; 3]")]
    if trait_public:
        trait = '''pub trait Sealed: Copy {
    type Buffer: 'static;
    fn write(self, buf: &mut Self::Buffer) -> &str;
}
'''
        sealed = "Sealed"
    else:
        trait = '''mod private {
    pub trait Sealed: Copy {
        type Buffer: 'static;
        fn write(self, buf: &mut Self::Buffer) -> &str;
    }
}
'''
        sealed = "private::Sealed"
    implementations = []
    for implementor, value, assoc in impls:
        implementations.append(f'''impl {sealed} for {implementor} {{
    type Buffer = {assoc};
    fn write(self, _buf: &mut Self::Buffer) -> &str {{ "" }}
}}
impl Integer for {implementor} {{}}
''')
    reuse_method = '''pub fn reuse<I: Integer>(&mut self, i: I) -> usize {
        let p = self.bytes.as_mut_ptr().cast::<I::Buffer>();
        i.write(unsafe { &mut *p });
        i.write(unsafe { &mut *p });
        0
    }
''' if reuse else ""
    return f'''
use std::mem::MaybeUninit;
{trait}
pub trait Integer: {sealed} {{}}
pub struct Buffer {{ bytes: [MaybeUninit<u8>; 8] }}
impl Buffer {{
    pub fn format<I: Integer>(&mut self, i: I) -> &str {{
        let p = self.bytes.as_mut_ptr().cast::<I::Buffer>();
        i.write(unsafe {{ &mut *p }})
    }}
    {reuse_method}
}}
{extra}
{''.join(implementations)}
'''


def wide_dispatch_fixture(same_width=False):
    fixture = r'''
use std::mem::MaybeUninit;
mod private {
    pub trait Sealed: Copy {
        type Buffer: 'static;
        fn write(self, buf: &mut Self::Buffer) -> &str;
    }
}
pub trait Integer: private::Sealed {}
pub struct Buffer { bytes: [MaybeUninit<u8>; 40] }
impl Buffer {
    pub fn format<I: Integer>(&mut self, i: I) -> &str {
        let p = self.bytes.as_mut_ptr().cast::<I::Buffer>();
        i.write(unsafe { &mut *p })
    }
}
impl private::Sealed for u128 {
    type Buffer = [MaybeUninit<u8>; 39];
    fn write(self, _buf: &mut Self::Buffer) -> &str {
        if self == u128::MAX { "umax" } else if self == (1u128 << 127) { "uhigh" } else { "u" }
    }
}
impl Integer for u128 {}
impl private::Sealed for i128 {
    type Buffer = [MaybeUninit<u8>; 40];
    fn write(self, _buf: &mut Self::Buffer) -> &str {
        if self == -1i128 { "minus" } else if self == i128::MIN { "imin" } else { "i" }
    }
}
impl Integer for i128 {}
pub fn outer<I: Integer>(buffer: &mut Buffer, value: I) -> &str { buffer.format(value) }
pub fn outer_u(buffer: &mut Buffer, value: u128) -> &str { outer(buffer, value) }
pub fn outer_i(buffer: &mut Buffer, value: i128) -> &str { outer(buffer, value) }
pub fn call_u(buffer: &mut Buffer, value: u128) -> &str { buffer.format(value) }
pub fn call_i(buffer: &mut Buffer, value: i128) -> &str { buffer.format(value) }
'''
    if same_width:
        fixture = fixture.replace(
            "type Buffer = [MaybeUninit<u8>; 40];",
            "type Buffer = [MaybeUninit<u8>; 39];",
        )
    return fixture

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BufferCastProofLimits(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        root = Path(tmp.name)
        (root / "probe.rs").write_text(source)
        port = root / "port"
        result = subprocess.run(
            [*CLI, root / "probe.rs", port],
            capture_output=True, text=True, timeout=600,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((port / "translation.json").read_text())
        blood = (port / "port.blood").read_text()
        self.addCleanup(tmp.cleanup)
        return {item["name"]: item for item in report["functions"]}, blood

    def test_private_trait_layout_proof_and_limits(self):
        cases = [
            ("public trait", buffer_fixture(trait_public=True)),
            ("wrong initialized element", buffer_fixture(impls=[("u8", "u8", "[u8; 3]")])),
            ("homonymous local element", buffer_fixture(
                extra="mod fake { pub struct MaybeUninit<T>(pub T); }\n#[derive(Clone, Copy)] pub struct LocalCopy;",
                impls=[("u8", "u8", "[fake::MaybeUninit<u8>; 3]")],
            )),
            ("generic implementor", buffer_fixture(
                extra="""#[derive(Clone, Copy)] pub struct Wrap<T: Copy>(T);
impl<T: Copy> private::Sealed for Wrap<T> {
    type Buffer = [std::mem::MaybeUninit<u8>; 3];
    fn write(self, _buf: &mut Self::Buffer) -> &str { "" }
}
impl<T: Copy> Integer for Wrap<T> {}
""",
                impls=[("u8", "u8", "[std::mem::MaybeUninit<u8>; 3]")],
            )),
        ]
        for label, source in cases:
            with self.subTest(label):
                functions, _ = self.translate(source)
                self.assertIsNotNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])

    def test_private_exact_impl_has_forwarding_witness(self):
        functions, blood = self.translate(buffer_fixture())
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertIn("impl BaTrait_private_Sealed<[Option<u8>; 3]> for u8", blood)
        self.assertIn("let baByteBuffer1: [Option<u8>; 3]", blood)
        self.assertIn("defer { for baByteOut1", blood)

    def test_u64_usize_witness_homonyms_stay_unemitted(self):
        functions, blood = self.translate(buffer_fixture(impls=[
            ("u64", "u64", "[std::mem::MaybeUninit<u8>; 20]"),
            ("usize", "usize", "[std::mem::MaybeUninit<u8>; 20]"),
        ]))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

    def test_wide_signed_unsigned_witnesses_stay_unemitted(self):
        functions, blood = self.translate(buffer_fixture(impls=[
            ("u128", "u128", "[std::mem::MaybeUninit<u8>; 39]"),
            ("i128", "i128", "[std::mem::MaybeUninit<u8>; 39]"),
        ]))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 39]> for (u64, u64)", blood)

    def test_wide_static_dispatch_preserves_type_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = wide_dispatch_fixture()
            source = root / "wide.rs"
            source.write_text(fixture)
            port = root / "port"
            subprocess.run(
                [*CLI, source, port],
                check=True, capture_output=True, text=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["Buffer_format", "u128_write", "i128_write", "call_u", "call_i"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["Buffer_format__u128"]["todo"], instances["Buffer_format__u128"])
            self.assertIsNone(instances["Buffer_format__i128"]["todo"], instances["Buffer_format__i128"])
            self.assertIsNone(instances["outer__u128"]["todo"], instances["outer__u128"])
            self.assertIsNone(instances["outer__i128"]["todo"], instances["outer__i128"])
            blood = (port / "port.blood").read_text()
            self.assertIn("u128_write(i, mut baDirectBuffer", blood)
            self.assertIn("i128_write(i, mut baDirectBuffer", blood)

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(fixture + r'''
fn main() {
    let mut unsigned_ones = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("u-ones={}", call_u(&mut unsigned_ones, u128::MAX));
    let mut signed_ones = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("i-ones={}", call_i(&mut signed_ones, -1i128));
    let mut unsigned_high = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("u-high={}", call_u(&mut unsigned_high, 1u128 << 127));
    let mut signed_high = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("i-high={}", call_i(&mut signed_high, i128::MIN));
}
''')
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-O", "-o", binary], check=True)
            oracle = dict(
                line.split("=", 1)
                for line in subprocess.check_output([binary], text=True).splitlines()
            )
            self.assertEqual(oracle, {
                "u-ones": "umax",
                "i-ones": "minus",
                "u-high": "uhigh",
                "i-high": "imin",
            })
            ones = "(18446744073709551615u64, 18446744073709551615u64)"
            high = "(0u64, 9223372036854775808u64)"
            with open(port / "port.blood", "a") as file:
                file.write(f'''
test "wide erased bits keep rustc type identity" {{
    let ones = {ones}
    let high = {high}
    let bu1 = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_u(mut bu1, ones) == "{oracle['u-ones']}"
    let bi1 = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_i(mut bi1, ones) == "{oracle['i-ones']}"
    let bu2 = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_u(mut bu2, high) == "{oracle['u-high']}"
    let bi2 = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_i(mut bi2, high) == "{oracle['i-high']}"
    let direct = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert Buffer_format<[Option<u8>; 39], (u64, u64)>(mut direct, ones) == "{oracle['u-ones']}"
}}
''')
            env, check, check_report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])

            negative = root / "negative-port"
            shutil.copytree(port, negative)
            with open(negative / "port.blood", "a") as file:
                file.write(f'''
test "signed wide key is not the unsigned witness" {{
    let wrong = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert Buffer_format<[Option<u8>; 40], (u64, u64)>(mut wrong, {ones}) == "must not typecheck"
}}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-db"],
                cwd=negative, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0, output[-2500:])
            self.assertIn("refused=1", output, output[-2500:])
            self.assertIn("type_mismatch", output, output[-2500:])

    def test_same_width_wide_impls_use_static_rustc_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = wide_dispatch_fixture(same_width=True)
            source = root / "wide_same.rs"
            source.write_text(fixture)
            port = root / "port"
            subprocess.run(
                [*CLI, source, port],
                check=True, capture_output=True, text=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["Buffer_format", "u128_write", "i128_write", "call_u", "call_i"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["Buffer_format__u128"]["todo"], instances["Buffer_format__u128"])
            self.assertIsNone(instances["Buffer_format__i128"]["todo"], instances["Buffer_format__i128"])
            blood = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_private_Sealed", blood)
            self.assertIn("u128_write(i, mut baDirectBuffer", blood)
            self.assertIn("i128_write(i, mut baDirectBuffer", blood)

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(fixture + r'''
fn main() {
    let mut unsigned_ones = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("u-ones={}", call_u(&mut unsigned_ones, u128::MAX));
    let mut signed_ones = Buffer { bytes: [MaybeUninit::new(88); 40] };
    println!("i-ones={}", call_i(&mut signed_ones, -1i128));
}
''')
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-O", "-o", binary], check=True)
            oracle = dict(
                line.split("=", 1)
                for line in subprocess.check_output([binary], text=True).splitlines()
            )
            self.assertEqual(oracle, {"u-ones": "umax", "i-ones": "minus"})
            ones = "(18446744073709551615u64, 18446744073709551615u64)"
            with open(port / "port.blood", "a") as file:
                file.write(f'''
test "same width wide static dispatch" {{
    let ones = {ones}
    let unsigned = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_u(mut unsigned, ones) == "{oracle['u-ones']}"
    let signed = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_i(mut signed, ones) == "{oracle['i-ones']}"
    let nested_unsigned = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert outer_u(mut nested_unsigned, ones) == "{oracle['u-ones']}"
    let nested_signed = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert outer_i(mut nested_signed, ones) == "{oracle['i-ones']}"
}}
''')
            env, check, check_report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])

            negative = root / "negative-port"
            shutil.copytree(port, negative)
            with open(negative / "port.blood", "a") as file:
                file.write(f'''
test "same width erased types have no dynamic witness" {{
    let direct = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert Buffer_format<[Option<u8>; 39], (u64, u64)>(mut direct, {ones}) == "must not typecheck"
}}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-db"],
                cwd=negative, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0, output[-2500:])
            self.assertIn("refused=1", output, output[-2500:])

    def test_duplicate_constant_values_must_match(self):
        def limits(equal):
            duplicate = 20 if equal else 21
            return buffer_fixture(
                impls=[("u64", "u64", "[std::mem::MaybeUninit<u8>; 20]")],
                extra=f"""pub trait Limited {{ const LIMIT: usize; }}
impl Limited for u64 {{ const LIMIT: usize = 20; }}
impl Limited for usize {{ const LIMIT: usize = {duplicate}; }}
pub fn limited<T: Limited>(value: T) -> usize {{
    let _ = value;
    T::LIMIT
}}
""",
            )

        _, blood = self.translate(limits(True))
        self.assertIn("impl BaTrait_Limited for u64", blood)
        _, blood = self.translate(limits(False))
        self.assertNotIn("impl BaTrait_Limited for u64", blood)

    def test_width_preserving_forwarder_allows_canonical_witness(self):
        forwarding = """impl private::Sealed for usize {
    type Buffer = <u64 as private::Sealed>::Buffer;
    fn write(self, buf: &mut Self::Buffer) -> &str { (self as u64).write(buf) }
}
impl Integer for usize {}
"""
        functions, blood = self.translate(buffer_fixture(
            impls=[("u64", "u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=forwarding,
        ))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

    def test_noncanonical_or_effectful_forwarders_stay_unemitted(self):
        wrong_target = """impl private::Sealed for u32 {
    type Buffer = [std::mem::MaybeUninit<u8>; 20];
    fn write(self, _buf: &mut Self::Buffer) -> &str { "" }
}
impl Integer for u32 {}
impl private::Sealed for usize {
    type Buffer = [std::mem::MaybeUninit<u8>; 20];
    fn write(self, buf: &mut Self::Buffer) -> &str { (self as u32).write(buf) }
}
impl Integer for usize {}
"""
        _, blood = self.translate(buffer_fixture(
            impls=[("u64", "u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=wrong_target,
        ))
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

        effectful = """impl private::Sealed for usize {
    type Buffer = <u64 as private::Sealed>::Buffer;
    fn write(self, buf: &mut Self::Buffer) -> &str {
        let _effect = 0;
        (self as u64).write(buf)
    }
}
impl Integer for usize {}
"""
        _, blood = self.translate(buffer_fixture(
            impls=[("u64", "u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=effectful,
        ))
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

    def test_reused_raw_pointer_stays_blocked(self):
        functions, _ = self.translate(buffer_fixture(reuse=True))
        self.assertIsNotNone(functions["Buffer_reuse"]["todo"], functions["Buffer_reuse"])


PINNED_POSITIVE = r'''
test "pinned initialized conversion" {
    assert slice_buffer_to_str([Option<u8>.Some(120u8), Option<u8>.Some(104u8), Option<u8>.Some(101u8), Option<u8>.Some(108u8), Option<u8>.Some(108u8), Option<u8>.Some(111u8)], 2u64) == "ello"
    assert slice_buffer_to_str([Option<u8>.Some(104u8), Option<u8>.Some(195u8), Option<u8>.Some(169u8)], 0u64) == "h\u{e9}"
    assert slice_buffer_to_str([Option<u8>.Some(97u8)], 1u64) == ""
}
'''

def pinned_unsigned_positive():
    def case(function, suffix, value, width):
        name = f"b_{function}_{value}"
        expected = str(value)
        offset = width - len(expected)
        initial = ", ".join(["Option<u8>.Some(88u8)"] * width)
        lines = [
            f"    let {name} = [{initial}]",
            f"    assert {function}({value}{suffix}, mut {name}) == \"{expected}\"",
        ]
        for index in range(width):
            byte = 88 if index < offset else ord(expected[index - offset])
            lines.append(f"    assert {name}[{index}] == Option<u8>.Some({byte}u8)")
        return lines

    def encoded_lines(variable, call, width, offset):
        initial = ", ".join(["Option<u8>.Some(88u8)"] * width)
        digits = "0000000123456789"
        lines = [
            f"    let {variable} = [{initial}]",
            f"    {call}(mut {variable}, 123456789u64)",
        ]
        for index in range(width):
            byte = 88 if index < offset else ord(digits[index - offset])
            lines.append(f"    assert {variable}[{index}] == Option<u8>.Some({byte}u8)")
        return lines

    lines = [
        "struct Off2 {}",
        "impl BaConst_usize for Off2 { fn value() -> u64 { 2 } }",
        'test "pinned unsigned writes preserve bytes and offsets" {',
    ]
    for function, suffix, value, width in [
        ("u8_write", "u8", 7, 3),
        ("u8_write", "u8", 255, 3),
        ("u16_write", "u16", 42, 5),
        ("u16_write", "u16", 65535, 5),
        ("u32_write", "u32", 100000, 10),
        ("u64_write", "u64", 18446744073709551615, 20),
        ("usize_write", "u64", 123456789, 20),
    ]:
        lines.extend(case(function, suffix, value, width))
    lines.extend(encoded_lines("enc_generic", "enc_16lsd<Off2>", 18, 2))
    lines.extend(encoded_lines("enc_specialized", "enc_16lsd__7", 23, 7))

    width = 39
    value = "123456789"
    offset = width - len(value)
    initial = ", ".join(["Option<u8>.Some(88u8)"] * width)
    lines.append(f"    let b_u128 = [{initial}]")
    lines.append(f"    assert u128_write(({value}u64, 0u64), mut b_u128) == \"{value}\"")
    for index in range(width):
        byte = 88 if index < offset else ord(value[index - offset])
        lines.append(f"    assert b_u128[{index}] == Option<u8>.Some({byte}u8)")
    lines.append("}")
    return "\n".join(lines) + "\n"


def pinned_buffer_format_positive():
    def byte(value):
        return f"Option<u8>.Some({value}u8)"

    def format_case(variable, assoc_width, blood_ty, suffix, value):
        text = str(value)
        offset = assoc_width - len(text)
        lines = [
            f"    let {variable} = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}",
            f"    assert Buffer_format<[Option<u8>; {assoc_width}], {blood_ty}>(mut {variable}, {value}{suffix}) == \"{text}\"",
        ]
        for index in range(40):
            expected = 88
            if index < assoc_width and index >= offset:
                expected = ord(text[index - offset])
            lines.append(f"    assert {variable}.bytes[{index}] == {byte(expected)}")
        return lines

    def format_wide_case(variable, tuple_value, text):
        assoc_width = 39
        offset = assoc_width - len(text)
        lines = [
            f"    let {variable} = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}",
            f"    assert Buffer_format<[Option<u8>; 39], (u64, u64)>(mut {variable}, {tuple_value}) == \"{text}\"",
        ]
        for index in range(40):
            expected = 88
            if index < assoc_width and index >= offset:
                expected = ord(text[index - offset])
            lines.append(f"    assert {variable}.bytes[{index}] == {byte(expected)}")
        return lines

    lines = ['test "pinned buffer format writes through byte views" {']
    lines.extend(format_case("fmt8", 3, "u8", "u8", 255))
    lines.append('    assert Buffer_format<[Option<u8>; 3], u8>(mut fmt8, 7u8) == "7"')
    lines.append(f"    assert fmt8.bytes[0] == {byte(ord('2'))}")
    lines.append(f"    assert fmt8.bytes[1] == {byte(ord('5'))}")
    lines.append(f"    assert fmt8.bytes[2] == {byte(ord('7'))}")
    lines.extend(format_case("fmt16", 5, "u16", "u16", 65535))
    lines.extend(format_case("fmt32", 10, "u32", "u32", 4294967295))
    lines.extend(format_case("fmt64", 20, "u64", "u64", 18446744073709551615))
    lines.extend(format_wide_case("fmt128zero", "(0u64, 0u64)", "0"))
    lines.extend(format_wide_case("fmt128high", "(0u64, 9223372036854775808u64)", "170141183460469231731687303715884105728"))
    lines.extend(format_wide_case("fmt128max", "(18446744073709551615u64, 18446744073709551615u64)", "340282366920938463463374607431768211455"))
    lines.append("}")
    return "\n".join(lines) + "\n"


PINNED_NEGATIVE = r'''
test "pinned uninitialized traps" {
    let text = slice_buffer_to_str([Option<u8>.Some(104u8), Option<u8>.None], 0u64)
    assert text == "h"
}
test "pinned invalid utf8 traps" {
    let text = slice_buffer_to_str([Option<u8>.Some(255u8)], 0u64)
    assert text == ""
}
test "pinned range bounds trap" {
    let text = slice_buffer_to_str([Option<u8>.Some(104u8)], 2u64)
    assert text == "h"
}
'''


def pinned_rust_format_oracle(checkout, root):
    oracle = root / "rust-oracle"
    (oracle / "src").mkdir(parents=True)
    (oracle / "Cargo.toml").write_text(f'''[package]
name = "itoa-format-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
itoa = {{ path = "{checkout}" }}
''')
    (oracle / "src/main.rs").write_text(r'''fn main() {
    let mut buffer = itoa::Buffer::new();
    println!("u8={}", buffer.format(255u8));
    println!("u16={}", buffer.format(65535u16));
    println!("u32={}", buffer.format(4294967295u32));
    println!("u64={}", buffer.format(18446744073709551615u64));
    println!("usize={}", buffer.format(123456789usize));
    println!("u128={}", buffer.format(123456789u128));
    println!("u128zero={}", buffer.format(0u128));
    println!("u128high={}", buffer.format(1u128 << 127));
    println!("u128max={}", buffer.format(u128::MAX));
}
''')
    output = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
        cwd=oracle, check=True, capture_output=True, text=True, timeout=300,
    ).stdout.splitlines()
    return dict(line.split("=", 1) for line in output)

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PinnedItoaSliceBuffer(unittest.TestCase):
    def test_pinned_slice_buffer_to_str(self):
        checkout = Path(os.environ.get("ITOA_CHECKOUT", "/home/ubuntu/repos/clones/itoa"))
        if not (checkout / "Cargo.toml").exists():
            self.skipTest("pinned itoa checkout unavailable")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [*CLI, checkout / "Cargo.toml", port],
                check=True, capture_output=True, text=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["slice_buffer_to_str"]["todo"], functions["slice_buffer_to_str"])
            self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
            for name in ["u8_write", "u16_write", "u32_write", "u64_write", "u128_write", "usize_write"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            oracle = pinned_rust_format_oracle(checkout, root)
            self.assertEqual(oracle, {
                "u8": "255",
                "u16": "65535",
                "u32": "4294967295",
                "u64": "18446744073709551615",
                "usize": "123456789",
                "u128": "123456789",
                "u128zero": "0",
                "u128high": "170141183460469231731687303715884105728",
                "u128max": "340282366920938463463374607431768211455",
            })
            with open(port / "port.blood", "a") as file:
                file.write(PINNED_POSITIVE)
                file.write(pinned_unsigned_positive())
                file.write(pinned_buffer_format_positive())
            env, check, check_report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "test-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", output, output[-2500:])

            negative = root / "negative-port"
            shutil.copytree(port, negative)
            with open(negative / "port.blood", "a") as file:
                file.write(PINNED_NEGATIVE)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "negative-db")],
                cwd=negative, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=6 passed=3 failed=3 skipped=0 refused=0", output, output[-2500:])
            self.assertIn("assertion_failed", output)
            self.assertIn("bounds_check", output)

            shadow = root / "itoa-shadow"
            shutil.copytree(checkout, shadow)
            with open(shadow / "src/lib.rs", "a") as file:
                file.write("\n\npub fn call_u128(buffer: &mut Buffer, value: u128) -> &str { buffer.format(value) }\n")
            shadow_port = root / "shadow-port"
            subprocess.run(
                [*CLI, shadow / "Cargo.toml", shadow_port],
                check=True, capture_output=True, text=True, timeout=600,
            )
            shadow_report = json.loads((shadow_port / "translation.json").read_text())
            shadow_functions = {item["name"]: item for item in shadow_report["functions"]}
            self.assertIsNone(shadow_functions["call_u128"]["todo"], shadow_functions["call_u128"])
            shadow_instances = {item["name"]: item for item in shadow_report["instances"]}
            self.assertIsNone(
                shadow_instances["Buffer_format__u128"]["todo"],
                shadow_instances["Buffer_format__u128"],
            )
            with open(shadow_port / "port.blood", "a") as file:
                file.write(f'''
test "pinned u128 specialized format edge bits" {{
    let high = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_u128(mut high, (0u64, 9223372036854775808u64)) == "{oracle['u128high']}"
    assert high.bytes[39] == Option<u8>.Some(88u8)
    let max = Buffer {{ bytes: [Option<u8>.Some(88u8); 40] }}
    assert call_u128(mut max, (18446744073709551615u64, 18446744073709551615u64)) == "{oracle['u128max']}"
    assert max.bytes[39] == Option<u8>.Some(88u8)
}}
''')
            shadow_root = root / "shadow-dbs"
            shadow_root.mkdir()
            env, check, check_report = run_blood(shadow_port, shadow_root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(check_report.get("diagnostics"), [], check_report)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "shadow-test-db"],
                cwd=shadow_port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])


if __name__ == "__main__":
    unittest.main()
