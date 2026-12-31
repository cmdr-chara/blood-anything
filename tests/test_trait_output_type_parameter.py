import json
import os
import shutil
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


LIB_RS = r"""
use num_traits::AsPrimitive;

#[derive(Copy, Clone)]
pub struct Measured(pub u8);

impl AsPrimitive<u32> for Measured {
    fn as_(self) -> u32 {
        self.0 as u32 + 7
    }
}

pub fn asp<T, F>(x: T) -> F
where
    T: Copy + AsPrimitive<F>,
    F: Copy + 'static,
{
    x.as_()
}

pub fn relay<T, F, I>(x: T, _spare: F) -> I
where T: Copy + AsPrimitive<F> + AsPrimitive<I>, F: Copy + 'static, I: Copy + 'static {
    asp::<T, I>(x)
}

pub fn both<T, F, I>(x: T) -> (F, I)
where T: Copy + AsPrimitive<F> + AsPrimitive<I>, F: Copy + 'static, I: Copy + 'static {
    (asp::<T, F>(x), asp::<T, I>(x))
}

pub fn mixed<T, F, I>(x: T) -> (F, I)
where T: Copy + AsPrimitive<F> + AsPrimitive<I>, F: Copy + 'static, I: Copy + 'static {
    (x.as_(), asp::<T, I>(x))
}

pub fn caller(x: u8) -> u32 {
    asp::<u8, u32>(x)
}

pub fn caller_wide(x: u8) -> u16 {
    asp::<u8, u16>(x)
}

pub fn custom(x: Measured) -> u32 {
    asp::<Measured, u32>(x)
}
"""

ORACLE = r"""
fn main() {
    assert_eq!(outprobe::asp::<u8, u32>(9), 9);
    assert_eq!(outprobe::asp::<u8, u16>(9), 9);
    assert_eq!(outprobe::asp::<outprobe::Measured, u32>(outprobe::Measured(9)), 16);
    assert_eq!(outprobe::relay::<u8, f32, u32>(9, 0.), 9);
    assert_eq!(outprobe::relay::<u8, f32, u16>(9, 0.), 9);
    assert_eq!(outprobe::caller(9), 9);
    assert_eq!(outprobe::caller_wide(9), 9);
    assert_eq!(outprobe::custom(outprobe::Measured(9)), 16);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TraitOutputTypeParameter(unittest.TestCase):
    def test_output_parameter_virtual_and_resolved_instances_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "outprobe"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2.19"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["asp", "relay", "caller", "caller_wide", "custom"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ("both", "mixed"):
                self.assertEqual(items[name]["todo"], "two instances of one parameterized trait")
            implementation = next(item for item in report["functions"] if item["rust"] == "<Measured as num_traits::AsPrimitive<u32>>::as_")
            self.assertIsNone(implementation["todo"], implementation["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("pub trait BaTrait_num_traits_AsPrimitive<T>", blood)
            self.assertIn("pub fn asp<T: Copy + BaTrait_num_traits_AsPrimitive<F> + std.Storable, F: Copy + std.Storable>", blood)

            # Blood 0.0.23 considers two impls on the same receiver
            # overlapping. Exercise both outputs in independent builds.
            for target in ("u16", "u32"):
                with self.subTest(target=target):
                    self.check_output(port, root, target)

    def check_output(self, port, root, target):
        program = '''namespace baport

impl BaTrait_num_traits_AsPrimitive<TARGET> for u8 {
    fn as__T(move arg0: u8) -> TARGET { (arg0).to_TARGET() }
}
impl BaTrait_num_traits_AsPrimitive<u32> for Measured {
    fn as__T(move arg0: Measured) -> u32 { (arg0.field0).to_u32() + 7u32 }
}

test "trait output type parameter" {
    assert asp<u8, TARGET>(9u8) == 9TARGET
    assert relay<u8, f32, TARGET>(9u8, 0.0f32) == 9TARGET
    assert asp<Measured, u32>(Measured { field0: 9u8 }) == 16u32
    assert asp__u8_u32(9u8) == 9u32
    assert asp__u8_u16(9u8) == 9u16
    assert asp__Measured_u32(Measured { field0: 9u8 }) == 16u32
    assert caller(9u8) == 9u32
    assert caller_wide(9u8) == 9u16
    assert custom(Measured { field0: 9u8 }) == 16u32
}
'''.replace("TARGET", target)
        (port / "output_parameter_test.blood").write_text(program)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / f"{target}-check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "output_parameter_test.blood", "--engine", "native", "--db", root / f"{target}-native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)




ASREF_APP = r'''
#[derive(Debug, PartialEq, Eq)]
pub struct IncCopy(pub u8);
impl Copy for IncCopy {}
impl Clone for IncCopy {
    fn clone(&self) -> Self { IncCopy(self.0 + 1) }
}
#[derive(Copy, Clone)]
pub struct BufU8(pub [u8; 3]);
impl AsRef<[u8]> for BufU8 {
    fn as_ref(&self) -> &[u8] { &self.0 }
}
impl AsRef<str> for BufU8 {
    fn as_ref(&self) -> &str {
        if self.0[0] == 88 {
            panic!("text guard");
        }
        "x"
    }
}
#[derive(Copy, Clone)]
pub struct BufInc(pub [IncCopy; 2]);
impl AsRef<[IncCopy]> for BufInc {
    fn as_ref(&self) -> &[IncCopy] { &self.0 }
}
#[derive(Copy, Clone)]
pub struct Guarded(pub [u8; 1]);
impl AsRef<[u8]> for Guarded {
    fn as_ref(&self) -> &[u8] {
        if self.0[0] == 99 {
            panic!("guard");
        }
        &self.0
    }
}
#[derive(Copy, Clone)]
pub struct Multi(pub [u8; 1], pub [u16; 1]);
impl AsRef<[u8]> for Multi {
    fn as_ref(&self) -> &[u8] { &self.0 }
}
impl AsRef<[u16]> for Multi {
    fn as_ref(&self) -> &[u16] { &self.1 }
}
pub fn clone_slice<T: Clone, B: AsRef<[T]> + ?Sized>(values: &B) -> Vec<T> {
    values.as_ref().to_vec()
}
pub fn caller(values: &BufU8) -> Vec<u8> {
    clone_slice(values)
}
pub fn direct(values: &BufU8) -> Vec<u8> {
    clone_slice::<u8, BufU8>(values)
}
pub fn caller_two(values: &BufU8) -> Vec<u8> {
    direct(values)
}
pub fn temp_array() -> Vec<u8> {
    [13u8, 14, 15].as_ref().to_vec()
}
pub fn temp_vec() -> Vec<u8> {
    AsRef::<[u8]>::as_ref(&vec![16u8, 17]).to_vec()
}
pub fn mixed_u8(values: &Multi) -> Vec<u8> {
    clone_slice::<u8, Multi>(values)
}
pub fn mixed_u16(values: &Multi) -> Vec<u16> {
    clone_slice::<u16, Multi>(values)
}
pub fn text_len<B: AsRef<str> + ?Sized>(values: &B) -> usize {
    values.as_ref().len()
}
pub fn text_caller(values: &BufU8) -> usize {
    text_len(values)
}
pub fn caller_inc(values: &BufInc) -> Vec<IncCopy> {
    clone_slice(values)
}
pub struct Hidden<'a>(pub &'a u8);
pub fn hidden_len<'a, B: AsRef<[Hidden<'a>]> + ?Sized>(values: &B) -> usize {
    values.as_ref().len()
}
pub struct Fixed<const N: usize>(pub [u8; N]);
pub fn fixed_len<B: AsRef<[Fixed<3>]> + ?Sized>(values: &B) -> usize {
    values.as_ref().len()
}
'''

ASREF_ORACLE = r'''
fn main() {
    let buf = app::BufU8([1, 2, 3]);
    assert_eq!(app::clone_slice::<u8, app::BufU8>(&buf), vec![1, 2, 3]);
    assert_eq!(app::caller(&buf), vec![1, 2, 3]);
    assert_eq!(app::direct(&buf), vec![1, 2, 3]);
    assert_eq!(app::caller_two(&buf), vec![1, 2, 3]);
    assert_eq!(app::temp_array(), vec![13, 14, 15]);
    assert_eq!(app::temp_vec(), vec![16, 17]);
    assert_eq!(app::text_len(&buf), 1);
    assert_eq!(app::text_caller(&buf), 1);
    let multi = app::Multi([7], [300]);
    assert_eq!(app::mixed_u8(&multi), vec![7]);
    assert_eq!(app::mixed_u16(&multi), vec![300]);
    let inc = app::BufInc([app::IncCopy(1), app::IncCopy(3)]);
    assert_eq!(
        app::clone_slice::<app::IncCopy, app::BufInc>(&inc),
        vec![app::IncCopy(2), app::IncCopy(4)]
    );
    assert_eq!(app::clone_slice::<u8, app::Guarded>(&app::Guarded([7])), vec![7]);
    assert!(std::panic::catch_unwind(|| {
        app::clone_slice::<u8, app::Guarded>(&app::Guarded([99]));
    }).is_err());
    assert!(std::panic::catch_unwind(|| {
        app::clone_slice::<app::IncCopy, app::BufInc>(&app::BufInc([
            app::IncCopy(255),
            app::IncCopy(0),
        ]));
    }).is_err());
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class AsRefToVec(unittest.TestCase):
    def test_parameterized_asref_to_vec_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(ASREF_APP)
            (package / "src/main.rs").write_text(ASREF_ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["BufU8_as_ref", "BufInc_as_ref", "Guarded_as_ref", "Multi_as_ref", "Multi_as_ref_2", "clone_slice", "caller", "direct", "caller_two", "temp_array", "temp_vec", "mixed_u8", "mixed_u16", "text_len", "text_caller"]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertIsNotNone(functions["caller_inc"]["todo"])
            self.assertIsNotNone(functions["hidden_len"]["todo"])
            self.assertIsNotNone(functions["fixed_len"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["clone_slice__u8_BufU8"]["todo"])
            self.assertIsNone(instances["clone_slice__u8_Multi"]["todo"])
            self.assertIsNone(instances["clone_slice__u16_Multi"]["todo"])
            self.assertIsNotNone(instances["clone_slice__IncCopy_BufInc"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("fn as_ref_T(arg0: Self) -> T from { arg0 }", blood)
            self.assertIn("impl BaTrait_std_convert_AsRefSlice<[u8]> for BufU8", blood)
            self.assertIn("impl BaTrait_std_convert_AsRefSlice<[IncCopy]> for BufInc", blood)
            self.assertIn("impl BaTrait_std_convert_AsRefSlice<[u8]> for Guarded", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRefSlice<[u8]> for Multi", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRefSlice<[u16]> for Multi", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRef for BufU8", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRefSlice<str> for BufU8", blood)

            clone_from = "    fn clone_from(mut arg0: Self, arg1: Self) -> ()\n" in blood
            def clone_impl(ty):
                extra = f"    fn clone_from(mut arg0: {ty}, arg1: {ty}) -> () {{ arg0 = arg1 }}\n" if clone_from else ""
                return f"impl BaTrait_std_clone_Clone for {ty} {{\n{extra}    fn clone_op(arg0: {ty}) -> {ty} {{ arg0 }}\n}}\n"
            clone_impls = clone_impl("BufU8") + clone_impl("BufInc") + clone_impl("Guarded")
            (port / "asref_test.blood").write_text(f'''namespace baport
{clone_impls}
impl BaTrait_std_convert_AsRef for BufU8 {{
    fn as_ref_str(arg0: Self) -> str {{
        if arg0.field0[0] == 88u8 {{ assert false }}
        "x"
    }}
}}
test "asref to vec" {{
    let direct_generic = clone_slice<u8, BufU8>(BufU8 {{ field0: [1u8, 2u8, 3u8] }})
    assert direct_generic == [1u8, 2u8, 3u8]
    let instance = clone_slice__u8_BufU8(BufU8 {{ field0: [4u8, 5u8, 6u8] }})
    assert instance == [4u8, 5u8, 6u8]
    let caller_out = caller(BufU8 {{ field0: [7u8, 8u8, 9u8] }})
    assert caller_out == [7u8, 8u8, 9u8]
    let direct_out = direct(BufU8 {{ field0: [10u8, 11u8, 12u8] }})
    assert direct_out == [10u8, 11u8, 12u8]
    let two_level = caller_two(BufU8 {{ field0: [18u8, 19u8, 20u8] }})
    assert two_level == [18u8, 19u8, 20u8]
    assert temp_array() == [13u8, 14u8, 15u8]
    assert temp_vec() == [16u8, 17u8]
    assert text_len<BufU8>(BufU8 {{ field0: [21u8, 0u8, 0u8] }}) == 1u64
    assert text_caller(BufU8 {{ field0: [22u8, 0u8, 0u8] }}) == 1u64
    let mixed = Multi {{ field0: [7u8], field1: [300u16] }}
    assert clone_slice__u8_Multi(mixed) == [7u8]
    assert clone_slice__u16_Multi(mixed) == [300u16]
    assert mixed_u8(mixed) == [7u8]
    assert mixed_u16(mixed) == [300u16]
    let effects = clone_slice<IncCopy, BufInc>(BufInc {{ field0: [IncCopy {{ field0: 1u8 }}, IncCopy {{ field0: 3u8 }}] }})
    assert effects.len() == 2u64
    assert effects[0].field0 == 2u8
    assert effects[1].field0 == 4u8
    let guarded = clone_slice<u8, Guarded>(Guarded {{ field0: [7u8] }})
    assert guarded == [7u8]
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "asref_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "asref_guard_test.blood").write_text(f'''namespace baport
test "asref guard panic" {{
    let _ = clone_slice<u8, Guarded>(Guarded {{ field0: [99u8] }})
}}
''')
            guarded = subprocess.run(["blood", "test", "asref_guard_test.blood", "--engine", "native", "--db", root / "guard.db"], cwd=port, env=env, capture_output=True, text=True)
            guard_output = guarded.stdout + guarded.stderr
            self.assertNotEqual(guarded.returncode, 0, guard_output)
            self.assertIn("blood trap: assertion_failed", guard_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", guard_output)

            (port / "asref_overflow_test.blood").write_text(f'''namespace baport
test "clone overflow panic" {{
    let _ = clone_slice<IncCopy, BufInc>(BufInc {{ field0: [IncCopy {{ field0: 255u8 }}, IncCopy {{ field0: 0u8 }}] }})
}}
''')
            overflow = subprocess.run(["blood", "test", "asref_overflow_test.blood", "--engine", "native", "--db", root / "overflow.db"], cwd=port, env=env, capture_output=True, text=True)
            overflow_output = overflow.stdout + overflow.stderr
            self.assertNotEqual(overflow.returncode, 0, overflow_output)
            self.assertIn("blood trap: integer_overflow", overflow_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", overflow_output)


NESTED_LIB_RS = r'''
pub struct Out<T>(pub Vec<T>);

impl From<u8> for Out<u8> {
    fn from(value: u8) -> Self {
        assert!(value < 250);
        Out(vec![value, value + 1])
    }
}

pub trait Consume<T> {
    fn consume(self) -> T;
}

impl Consume<Vec<u8>> for u8 {
    fn consume(self) -> Vec<u8> {
        assert!(self != 9);
        vec![self, self + 1]
    }
}

pub fn consume_into<T, I: Into<Out<T>>>(input: I) -> Out<T> {
    input.into()
}

pub fn consume_custom<T, I: Consume<Vec<T>>>(input: I) -> Vec<T> {
    input.consume()
}

pub fn consume_vec<T, I: Into<Vec<T>>>(input: I) -> Vec<T> {
    input.into()
}

pub fn caller(x: u8) -> u8 {
    consume_into::<u8, u8>(x).0[0]
}

pub fn custom_caller(x: u8) -> u8 {
    consume_custom::<u8, u8>(x)[0]
}

pub fn vec_caller(x: u8) -> u8 {
    consume_vec::<u8, Vec<u8>>(vec![x])[0]
}

pub fn consume_borrowed_ignore<'a, T: 'a, I: Consume<Vec<&'a T>>>(input: I) {
    let _ = input.consume();
}

pub fn consume_raw_ignore<T, I: Consume<Vec<*const T>>>(input: I) {
    let _ = input.consume();
}

pub struct Hidden<'a> {
    pub value: &'a u8,
}

pub fn consume_hidden_lifetime<'a, I: Consume<Vec<Hidden<'a>>>>(input: I) {
    let _ = input.consume();
}

pub struct Fixed<const N: usize>(pub [u8; N]);

pub fn consume_const_three<I: Consume<Vec<Fixed<3>>>>(input: I) {
    let _ = input.consume();
}

pub fn consume_const_four<I: Consume<Vec<Fixed<4>>>>(input: I) {
    let _ = input.consume();
}
'''

NESTED_MAIN_RS = r'''
use nestedarg::{caller, consume_custom, consume_into, consume_vec, custom_caller, vec_caller};

fn main() {
    println!("test \"nested trait type arguments\" {{");
    for x in [0u8, 5, 249] {
        let direct = consume_into::<u8, u8>(x);
        println!("    assert consume_into<u8, u8>({x}u8).field0[0] == {}u8", direct.0[0]);
        println!("    assert consume_into<u8, u8>({x}u8).field0[1] == {}u8", direct.0[1]);
        println!("    assert consume_into__u8_u8({x}u8).field0[0] == {}u8", direct.0[0]);
        println!("    assert caller({x}u8) == {}u8", caller(x));
    }
    for x in [0u8, 5, 254] {
        let direct = consume_custom::<u8, u8>(x);
        println!("    assert consume_custom<u8, u8>({x}u8)[0] == {}u8", direct[0]);
        println!("    assert consume_custom<u8, u8>({x}u8)[1] == {}u8", direct[1]);
        println!("    assert consume_custom__u8_u8({x}u8)[0] == {}u8", direct[0]);
        println!("    assert custom_caller({x}u8) == {}u8", custom_caller(x));
    }
    for x in [0u8, 5, 254] {
        let direct = consume_vec::<u8, Vec<u8>>(vec![x]);
        println!("    assert consume_vec<u8, Vec<u8>>([{x}u8])[0] == {}u8", direct[0]);
        println!("    assert consume_vec__u8_std__vec__Vec_u8_([{x}u8])[0] == {}u8", direct[0]);
        println!("    assert vec_caller({x}u8) == {}u8", vec_caller(x));
    }
    println!("}}");
}
'''

CUSTOM_WITNESS = r'''namespace baport

impl BaTrait_Consume<Vec<u8>> for u8 {
    fn consume_T(move arg0: u8) -> Vec<u8> { u8_consume(arg0) }
}
impl BaTrait_std_convert_Into<Vec<u8>> for Vec<u8> {
    fn into_T(move arg0: Vec<u8>) -> Vec<u8> { arg0 }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NestedTraitTypeArgument(unittest.TestCase):
    def test_composite_trait_arguments_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "nestedarg"
version = "0.1.0"
edition = "2021"
[workspace]
""")
            (crate / "src/lib.rs").write_text(NESTED_LIB_RS)
            (crate / "src/main.rs").write_text(NESTED_MAIN_RS)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True, timeout=300,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port],
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["consume_into", "consume_custom", "consume_vec", "caller", "custom_caller", "vec_caller"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["consume_borrowed_ignore"]["todo"])
            self.assertIsNotNone(functions["consume_raw_ignore"]["todo"])
            self.assertIsNotNone(functions["consume_hidden_lifetime"]["todo"])
            self.assertIsNotNone(functions["consume_const_three"]["todo"])
            self.assertIsNotNone(functions["consume_const_four"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn consume_into<T: std.Storable, I: BaTrait_std_convert_Into<Out<T>>>", blood)
            self.assertIn("pub fn consume_custom<T: std.Storable, I: BaTrait_Consume<Vec<T>>>", blood)
            self.assertIn("pub fn consume_vec<T: std.Storable, I: BaTrait_std_convert_Into<Vec<T>>>", blood)
            self.assertIn("impl BaTrait_std_convert_Into<Out<u8>> for u8", blood)
            (port / "nested_trait_test.blood").write_text(CUSTOM_WITNESS + oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "nested_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            traps = [
                ("into conversion panic", "consume_into<u8, u8>(250u8)"),
                ("custom conversion panic", "consume_custom<u8, u8>(9u8)"),
                ("custom conversion overflow", "consume_custom<u8, u8>(255u8)"),
            ]
            for index, (name, call) in enumerate(traps):
                with self.subTest(name=name):
                    traproot = root / f"trapdir{index}"
                    traproot.mkdir()
                    shutil.copy2(port / "port.blood", traproot / "port.blood")
                    shutil.copy2(port / "package.blood", traproot / "package.blood")
                    test = traproot / f"trap{index}.blood"
                    test.write_text(CUSTOM_WITNESS + f'''test "{name}" {{
    let _ = {call}
}}
''')
                    trapped = subprocess.run(
                        ["blood", "test", test.name, "--engine", "native", "--db", root / f"trap{index}.db"],
                        cwd=traproot, env=env, capture_output=True, text=True, timeout=600,
                    )
                    trap_output = trapped.stdout + trapped.stderr
                    self.assertNotEqual(trapped.returncode, 0, trap_output)
                    self.assertIn("blood trap:", trap_output)



if __name__ == "__main__":
    unittest.main()
