import json
import os
import shutil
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
}
test "invalid utf8 traps" {
    let text = slice_tail([Option<u8>.Some(255u8)], 0u64)
}
test "unchecked range bounds trap" {
    let text = slice_tail([Option<u8>.Some(104u8)], 2u64)
}
'''


def run_blood(port, root):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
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
            (port / "utf8_test.blood").write_text("namespace baport\n" + oracle)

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
            with open(negative / "utf8_test.blood", "a") as file:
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

    def test_reused_raw_pointer_stays_blocked(self):
        functions, _ = self.translate(buffer_fixture(reuse=True))
        self.assertIsNotNone(functions["Buffer_reuse"]["todo"], functions["Buffer_reuse"])

