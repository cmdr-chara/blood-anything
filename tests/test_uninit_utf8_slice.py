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

pub unsafe fn safe_indirect(f: fn(u8) -> u8, x: u8) -> u8 {
    f(x)
}

pub trait Read {
    unsafe fn read(&self, index: usize) -> u8;
}

pub unsafe fn unproven_read<T: Read>(input: &T) -> u8 {
    unsafe { input.read(0) }
}

pub unsafe fn unsafe_pointer(f: &unsafe fn(u8) -> u8) -> u8 {
    unsafe { f(1) }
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
    println!(
        "    assert pure_unsafe() == {}u8",
        unsafe { probe::pure_unsafe() }
    );
    println!(
        "    assert safe_indirect({{ (x: u8) -> u8 => {{ x + 1 }} }}, 4u8) == {}u8",
        unsafe { probe::safe_indirect(|x| x + 1, 4) }
    );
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
    {
        let mut writable = initialized(&[1u8, 2, 3]);
        unsafe { probe::write_unchecked(&mut writable, 1) };
        let written = unsafe { writable[1].assume_init() };
        println!("    {{");
        println!("        let writable: [Option<u8>; 3] = [Option<u8>.Some(1u8), Option<u8>.Some(2u8), Option<u8>.Some(3u8)]");
        println!("        write_unchecked(mut writable, 1u64)");
        println!("        assert writable[1] == Option<u8>.Some({}u8)", written);
        println!("    }}");
    }
    for index in [0usize, 2] {
        let mut readable = vec![4u8, 5, 6];
        let read = unsafe { probe::mutable_unchecked_read(&mut readable, index) };
        println!("    {{");
        println!("        let readable: [u8; 3] = [4u8, 5u8, 6u8]");
        println!("        assert mutable_unchecked_read(mut readable, {}u64) == {}u8", index, read);
        println!("    }}");
    }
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
    def test_safe_homonym_in_unsafe_body_uses_dependency_result(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST + '[dependencies]\ncore = { path = "fakecore" }\n')
            (root / "fakecore/src").mkdir(parents=True)
            (root / "fakecore/Cargo.toml").write_text(FAKE_CORE_MANIFEST)
            (root / "fakecore/src/lib.rs").write_text(
                "pub mod hint { pub fn unreachable_unchecked() -> u8 { 73 } }"
            )
            (root / "src/lib.rs").write_text("""
pub unsafe fn fake_hint() -> u8 { core::hint::unreachable_unchecked() }
pub fn safe_caller() -> u8 { unsafe { fake_hint() } }
""")
            (root / "src/main.rs").write_text('fn main() { println!("{}", probe::safe_caller()); }')
            expected = int(subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True
            ))
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, capture_output=True)
            (port / "hint_test.blood").write_text(f"""namespace baport
test "ordinary function in a dependency named core" {{
    assert fake_hint() == {expected}u8
    assert safe_caller() == {expected}u8
}}
""")
            env, check, report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(report["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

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
            for name in ["slice_tail", "slice_whole", "checked_tail", "unchecked_len", "pure_unsafe", "safe_indirect", "write_unchecked", "mutable_unchecked_read"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            for name in [
                "raw_read",
                "unproven_read",
                "unsafe_pointer",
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


def buffer_fixture(trait_public=False, impls=None, extra="", reuse=False, reexport=False, storage=8):
    if impls is None:
        impls = [("u8", "[std::mem::MaybeUninit<u8>; 3]")]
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
    for implementor, assoc in impls:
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
    exported = "pub use private::Sealed;\n" if reexport and not trait_public else ""
    return f'''
use std::mem::MaybeUninit;
{trait}
{exported}
pub trait Integer: {sealed} {{}}
pub struct Buffer {{ bytes: [MaybeUninit<u8>; {storage}] }}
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

@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BufferCastProofLimits(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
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
        return {item["name"]: item for item in report["functions"]}, blood

    def test_private_trait_layout_proof_and_limits(self):
        cases = [
            ("public trait", buffer_fixture(trait_public=True)),
            ("public reexport", buffer_fixture(reexport=True)),
            ("too small storage", buffer_fixture(storage=2)),
            ("wrong initialized element", buffer_fixture(impls=[("u8", "[u8; 3]")])),
            ("homonymous local element", buffer_fixture(
                extra="mod fake { pub struct MaybeUninit<T>(pub T); }\n#[derive(Clone, Copy)] pub struct LocalCopy;",
                impls=[("u8", "[fake::MaybeUninit<u8>; 3]")],
            )),
            ("generic implementor", buffer_fixture(
                extra="""#[derive(Clone, Copy)] pub struct Wrap<T: Copy>(T);
impl<T: Copy> private::Sealed for Wrap<T> {
    type Buffer = [std::mem::MaybeUninit<u8>; 3];
    fn write(self, _buf: &mut Self::Buffer) -> &str { "" }
}
impl<T: Copy> Integer for Wrap<T> {}
""",
                impls=[("u8", "[std::mem::MaybeUninit<u8>; 3]")],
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

    def test_pointer_width_witness_homonyms_stay_unemitted(self):
        functions, blood = self.translate(buffer_fixture(impls=[
            ("u64", "[std::mem::MaybeUninit<u8>; 20]"),
            ("usize", "[std::mem::MaybeUninit<u8>; 20]"),
        ], storage=64))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

    def test_wide_signed_unsigned_witnesses_stay_unemitted(self):
        functions, blood = self.translate(buffer_fixture(impls=[
            ("u128", "[std::mem::MaybeUninit<u8>; 39]"),
            ("i128", "[std::mem::MaybeUninit<u8>; 39]"),
        ], storage=64))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 39]> for (u64, u64)", blood)

    def test_duplicate_constant_values_must_match(self):
        def limits(equal):
            duplicate = 20 if equal else 21
            return buffer_fixture(
                impls=[("u64", "[std::mem::MaybeUninit<u8>; 20]")],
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
        self.assertEqual("impl BaTrait_Limited for u64" in blood, struct.calcsize("P") == 8)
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
            impls=[("u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=forwarding, storage=64,
        ))
        self.assertIsNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])
        self.assertEqual(
            "impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64" in blood,
            struct.calcsize("P") == 8,
        )

    def test_noncanonical_or_effectful_forwarders_stay_unemitted(self):
        wrong_target = """impl private::Sealed for u8 {
    type Buffer = [std::mem::MaybeUninit<u8>; 20];
    fn write(self, _buf: &mut Self::Buffer) -> &str { "" }
}
impl Integer for u8 {}
impl private::Sealed for usize {
    type Buffer = [std::mem::MaybeUninit<u8>; 20];
    fn write(self, buf: &mut Self::Buffer) -> &str { (self as u8).write(buf) }
}
impl Integer for usize {}
"""
        _, blood = self.translate(buffer_fixture(
            impls=[("u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=wrong_target, storage=64,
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
            impls=[("u64", "[std::mem::MaybeUninit<u8>; 20]")],
            extra=effectful, storage=64,
        ))
        self.assertNotIn("impl BaTrait_private_Sealed<[Option<u8>; 20]> for u64", blood)

    def test_overloaded_derefmut_base_stays_blocked(self):
        source = buffer_fixture(extra='''
use std::ops::{Deref, DerefMut};
pub struct Inner { bytes: [MaybeUninit<u8>; 8] }
pub struct Outer { inner: Inner, count: u32 }
impl Deref for Outer { type Target = Inner; fn deref(&self) -> &Inner { &self.inner } }
impl DerefMut for Outer { fn deref_mut(&mut self) -> &mut Inner { self.count += 1; &mut self.inner } }
pub struct Buffer2 { outer: Outer }
impl Buffer2 {
    pub fn format<I: Integer>(&mut self, i: I) -> &str {
        let p = self.outer.bytes.as_mut_ptr().cast::<I::Buffer>();
        i.write(unsafe { &mut *p })
    }
}
''')
        functions, _ = self.translate(source)
        self.assertIsNotNone(functions["Buffer2_format"]["todo"], functions["Buffer2_format"])

    def test_gat_and_reassigned_reference_stay_blocked(self):
        gat = '''
use std::mem::MaybeUninit;
mod private {
    pub trait Sealed: Copy {
        type Buffer<const N: usize>: 'static;
        fn write(self, buf: &mut Self::Buffer<3>) -> &str;
    }
}
pub trait Integer: private::Sealed {}
pub struct Buffer { bytes: [MaybeUninit<u8>; 8] }
impl Buffer {
    pub fn format<I: Integer>(&mut self, i: I) -> &str {
        let p = self.bytes.as_mut_ptr().cast::<<I as private::Sealed>::Buffer<3>>();
        i.write(unsafe { &mut *p })
    }
}
impl private::Sealed for u8 {
    type Buffer<const N: usize> = [MaybeUninit<u8>; 3];
    fn write(self, _buf: &mut Self::Buffer<3>) -> &str { "" }
}
impl Integer for u8 {}
'''
        functions, _ = self.translate(gat)
        self.assertIsNotNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])

        lifetime_gat = gat.replace("type Buffer<const N: usize>: 'static", "type Buffer<'a>: 'static")
        lifetime_gat = lifetime_gat.replace("Self::Buffer<3>", "Self::Buffer<'static>")
        lifetime_gat = lifetime_gat.replace("private::Sealed>::Buffer<3>", "private::Sealed>::Buffer<'static>")
        lifetime_gat = lifetime_gat.replace("type Buffer<const N: usize> =", "type Buffer<'a> =")
        lifetime_gat = lifetime_gat.replace("fn write(self, buf: &mut Self::Buffer<'static>) -> &str", "fn write(self, buf: &'static mut Self::Buffer<'static>) -> &'static str")
        lifetime_gat = lifetime_gat.replace("fn write(self, _buf: &mut Self::Buffer<'static>) -> &str", "fn write(self, _buf: &'static mut Self::Buffer<'static>) -> &'static str")
        functions, _ = self.translate(lifetime_gat)
        self.assertIsNotNone(functions["Buffer_format"]["todo"], functions["Buffer_format"])

        reassigned = '''
use std::mem::MaybeUninit;
use private::Sealed;
mod private {
    pub trait Sealed: Copy {
        type Buffer: 'static;
        fn write(self, buf: &mut Self::Buffer) -> &str;
    }
}
impl private::Sealed for u8 {
    type Buffer = [MaybeUninit<u8>; 3];
    fn write(self, _buf: &mut Self::Buffer) -> &str { "" }
}
pub fn probe() -> u32 {
    let mut a = [MaybeUninit::new(0u8); 8];
    let mut b = [MaybeUninit::new(0u8); 8];
    let mut x = &mut a;
    let ptr = x.as_mut_ptr().cast::<<u8 as private::Sealed>::Buffer>();
    x = &mut b;
    1u8.write(unsafe { &mut *ptr });
    0
}
'''
        functions, _ = self.translate(reassigned)
        self.assertIsNotNone(functions["probe"]["todo"], functions["probe"])

    def test_reused_raw_pointer_stays_blocked(self):
        functions, _ = self.translate(buffer_fixture(reuse=True))
        self.assertIsNotNone(functions["Buffer_reuse"]["todo"], functions["Buffer_reuse"])

    def test_hidden_and_loop_pointer_reuses_stay_blocked(self):
        for use in ["let _ = p;", "let _capture = || p;"]:
            source = buffer_fixture().replace("i.write(unsafe", use + " i.write(unsafe")
            functions, _ = self.translate(source)
            self.assertIsNotNone(functions["Buffer_format"]["todo"])
        looped = buffer_fixture().replace(
            "i.write(unsafe { &mut *p })",
            'loop { i.write(unsafe { &mut *p }); if true { break ""; } }',
        )
        functions, _ = self.translate(looped)
        self.assertIsNotNone(functions["Buffer_format"]["todo"])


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

    lines = ['test "pinned buffer format writes through byte views" {']
    lines.extend(format_case("fmt8", 3, "u8", "u8", 255))
    lines.append('    assert Buffer_format<[Option<u8>; 3], u8>(mut fmt8, 7u8) == "7"')
    lines.append(f"    assert fmt8.bytes[0] == {byte(ord('2'))}")
    lines.append(f"    assert fmt8.bytes[1] == {byte(ord('5'))}")
    lines.append(f"    assert fmt8.bytes[2] == {byte(ord('7'))}")
    lines.extend(format_case("fmt16", 5, "u16", "u16", 65535))
    lines.extend(format_case("fmt32", 10, "u32", "u32", 4294967295))
    lines.extend(format_case("fmt64", 20, "u64", "u64", 18446744073709551615))
    lines.extend(format_case("fmts8", 4, "i8", "i8", -128))
    lines.extend(format_case("fmts16", 6, "i16", "i16", -32768))
    lines.extend(format_case("fmts32", 11, "i32", "i32", -2147483648))
    lines.extend(format_case("fmts64", 20, "i64", "i64", -9223372036854775808))
    lines.extend([
        "    let reusei8 = Buffer { bytes: [Option<u8>.Some(88u8); 40] }",
        "    assert Buffer_format<[Option<u8>; 4], i8>(mut reusei8, -12i8) == \"-12\"",
        "    assert Buffer_format<[Option<u8>; 4], i8>(mut reusei8, 7i8) == \"7\"",
        f"    assert reusei8.bytes[0] == {byte(88)}",
        f"    assert reusei8.bytes[1] == {byte(ord('-'))}",
        f"    assert reusei8.bytes[2] == {byte(ord('1'))}",
        f"    assert reusei8.bytes[3] == {byte(ord('7'))}",
        f"    assert reusei8.bytes[4] == {byte(88)}",
    ])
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


def pinned_format_specializations(checkout, root):
    # A standalone translation has no concrete calls to Buffer::format.
    # Instantiate every Rust implementation in a temporary copy.
    source = root / "src"
    shutil.copytree(checkout / "src", source)
    types = [prefix + suffix for prefix in ("u", "i")
             for suffix in ("8", "16", "32", "64", "size", "128")]
    with (source / "lib.rs").open("a") as lib:
        lib.write("\npub fn outer<I: Integer>(b: &mut Buffer, x: I) -> &str { b.format(x) }\n")
        for ty in types:
            lib.write(f"\npub fn real_{ty}(b: &mut Buffer, x: {ty}) -> &str {{ b.format(x) }}\n")
            lib.write(f"pub fn nested_{ty}(b: &mut Buffer, x: {ty}) -> &str {{ outer(b, x) }}\n")
    rustc = ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021"]
    subprocess.run([*rustc, "--crate-name", "sample", "--crate-type=rlib", source / "lib.rs",
                    "-o", root / "libsample.rlib"], check=True)

    def inputs(ty):
        # Identical bits must select different writers even through outer<I>.
        if ty == "u128":
            return ["u128::MAX", "1u128 << 127", "7", "0"]
        if ty == "i128":
            return ["i128::MIN", "-1", "7", "i128::MAX"]
        if ty.startswith("i"):
            return [f"{ty}::MIN", "7", f"{ty}::MAX"]
        return [f"{ty}::MAX", "7", "0"]

    calls = []
    for ty in types:
        for value in inputs(ty):
            calls.append(f'println!("{{}}", sample::real_{ty}(&mut buf, {value}));')
    oracle = root / "oracle.rs"
    oracle.write_text("fn main() { let mut buf = sample::Buffer::new();\n"
                      + "\n".join(calls) + "\n}")
    subprocess.run([*rustc, oracle, "--extern", f"sample={root / 'libsample.rlib'}",
                    "-o", root / "oracle"], check=True)
    results = iter(subprocess.check_output([root / "oracle"], text=True).splitlines())
    lines = []
    for ty in types:
        texts = [next(results) for _ in inputs(ty)]
        width = len(texts[0])
        bits = struct.calcsize("P") * 8 if ty.endswith("size") else int(ty[1:])
        blood_ty = f"{ty[0]}{bits}"
        lines.append(f'test "format {ty}" {{')
        names = [f"real_{ty}", f"Buffer_format__{ty}", f"nested_{ty}", f"outer__{ty}"]
        # The two-word representation erases signedness. Only specialized
        # calls can dispatch on Rust's original 128-bit type.
        if bits != 128:
            for generic in ("Buffer_format", "outer"):
                names.append(f"{generic}<[Option<u8>; {width}], {blood_ty}>")
        for index in range(len(names)):
            lines.append(f"    let buf{index} = Buffer_new()")
        expected = [None] * 40
        for text in texts:
            expected[width - len(text):width] = text.encode("ascii")
            if bits == 128:
                value = int(text) % (1 << 128)
                arg = f"({value % (1 << 64)}u64, {value >> 64}u64)"
            else:
                arg = text + blood_ty
            for slot, name in enumerate(names):
                lines.append(f'    assert {name}(mut buf{slot}, {arg}) == "{text}"')
                for index, byte in enumerate(expected):
                    if byte is None:
                        lines.append(f"    assert buf{slot}.bytes[{index}].is_none()")
                    else:
                        lines.append(f"    assert buf{slot}.bytes[{index}] == Option<u8>.Some({byte}u8)")
        lines.append("}")
    manifest = root / "Cargo.toml"
    manifest.write_text(MANIFEST)
    return manifest, "\n".join(lines) + "\n"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PinnedItoaSliceBuffer(unittest.TestCase):
    def test_pinned_format_specializations(self):
        checkout = Path(os.environ.get("ITOA_CHECKOUT", "/home/ubuntu/repos/clones/itoa"))
        if not (checkout / "Cargo.toml").exists():
            self.skipTest("pinned itoa checkout unavailable")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, assertions = pinned_format_specializations(checkout, root)
            port = root / "port"
            subprocess.run([*CLI, source, port],
                           check=True, capture_output=True, text=True, timeout=600)
            with (port / "port.blood").open("a") as file:
                file.write(assertions)
            env, check, report = run_blood(port, root)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(report["diagnostics"], [])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=12 passed=12 failed=0 skipped=0 refused=0", output, output[-2500:])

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


if __name__ == "__main__":
    unittest.main()
