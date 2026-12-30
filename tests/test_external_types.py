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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ExternalTypes(unittest.TestCase):
    def test_std_structural_types_verify_edges(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "external.rs"
            port = root / "port"
            source.write_text(r"""
use std::num::Wrapping;
pub fn split_low(n: u64) -> u32 {
    let low = Wrapping((n as u32).wrapping_add(3));
    let high = Wrapping(((n >> 32) as u32).wrapping_mul(5));
    low.0.wrapping_add(high.0)
}
pub fn bound_value(n: u32) -> u32 {
    match std::ops::Bound::Included(n.wrapping_mul(3)) {
        std::ops::Bound::Included(x) => x.wrapping_add(1),
        std::ops::Bound::Excluded(x) => x.wrapping_add(2),
        std::ops::Bound::Unbounded => 0,
    }
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "32"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["translated"], 2)
            self.assertEqual(report["verified_symbols"], ["split_low", "bound_value"])
            self.assertEqual(report["verified_samples"], 64)
            subprocess.run(["blood", "check"], cwd=port, check=True)

    def test_erased_container_len_is_not_an_external_field(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "holder.rs"
            port = root / "port"
            source.write_text(r"""
use std::collections::BTreeMap;
pub struct Holder {
    pub map: BTreeMap<u64, u64>,
}
pub fn count(x: &Holder) -> usize {
    x.map.len()
}
""")
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            blood = (port / "port.blood").read_text()
            self.assertIn("x.map.len()", blood)
            self.assertNotIn(".length", blood)
            subprocess.run(["blood", "check"], cwd=port, check=True)

    def test_noncopy_and_rejected_external_types(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(r"""
pub struct Owned<T> {
    pub value: T,
    pub data: Vec<u8>,
}
pub struct Pair<T> {
    pub first: T,
    pub second: T,
}
impl<T: Copy> Pair<T> {
    pub fn first(&self) -> T {
        self.first
    }
    pub fn both(&self) -> (T, T) {
        (self.first, self.second)
    }
    pub fn second_ref(&self) -> &T {
        &self.second
    }
    pub fn consuming(self) -> T {
        self.first
    }
    pub fn mutable(&mut self) -> T {
        self.first
    }
}
impl Pair<u32> {
    pub fn computed(&self) -> u32 {
        self.first.wrapping_add(1)
    }
}
pub struct WithDrop<T> {
    pub value: T,
}
impl<T> Drop for WithDrop<T> {
    fn drop(&mut self) {}
}
pub union Bits {
    pub word: u32,
    pub bytes: [u8; 4],
}
pub enum Never {}
pub mod a {
    pub struct B {
        pub x: u32,
    }
}
pub struct a__B {
    pub x: u32,
}
pub fn ratio(a: f64, b: f64) -> f64 {
    a / b
}
pub fn drop_temp(n: u32) -> u32 {
    let _d = WithDrop { value: n };
    n.wrapping_add(1)
}
""")
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndep = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(r"""
pub fn make(v: u32) -> dep::Owned<u32> {
    dep::Owned { value: v, data: vec![v as u8] }
}
pub fn pass(x: dep::Owned<u32>) -> dep::Owned<u32> {
    x
}
pub fn read(x: &dep::Owned<u32>) -> u32 {
    x.value
}
pub fn swap<T: Copy>(x: dep::Pair<T>) -> dep::Pair<T> {
    dep::Pair { first: x.second, second: x.first }
}
pub fn access_pair(n: u32) -> u32 {
    let pair = dep::Pair { first: n, second: n.wrapping_mul(3) };
    pair.first().wrapping_add(pair.both().1)
}
pub fn access_ref(n: u32) -> u32 {
    let pair = dep::Pair { first: n, second: n.wrapping_mul(3) };
    pair.first().wrapping_add(*pair.second_ref())
}
pub fn access_consuming(n: u32) -> u32 {
    let pair = dep::Pair { first: n, second: n.wrapping_mul(3) };
    pair.consuming()
}
pub fn access_mutable(n: u32) -> u32 {
    let mut pair = dep::Pair { first: n, second: n.wrapping_mul(3) };
    pair.mutable()
}
pub fn access_computed(n: u32) -> u32 {
    let pair = dep::Pair { first: n, second: n.wrapping_mul(3) };
    pair.computed()
}
pub struct Slots(dep::Pair<u32>);
impl std::ops::Index<usize> for Slots {
    type Output = dep::Pair<u32>;
    fn index(&self, _: usize) -> &Self::Output {
        &self.0
    }
}
pub fn access_overloaded(n: u32) -> u32 {
    let slots = Slots(dep::Pair { first: n, second: n.wrapping_mul(3) });
    let (a, b) = slots[0].both();
    a.wrapping_add(b)
}
fn nextf(x: &mut f64) -> f64 {
    *x += 1.0;
    *x
}
pub fn access_order(n: u32) -> u64 {
    let mut x = n as f64;
    dep::ratio(nextf(&mut x), nextf(&mut x)).to_bits()
}
pub fn access_drop_temp(n: u32) -> u32 {
    dep::drop_temp(n)
}
pub fn pass_vec(x: dep::Owned<Vec<u8>>) -> dep::Owned<Vec<u8>> {
    x
}
pub fn swap_vec(x: dep::Pair<Vec<u8>>) -> dep::Pair<Vec<u8>> {
    dep::Pair { first: x.second, second: x.first }
}
pub fn pass_drop(x: dep::WithDrop<u32>) -> dep::WithDrop<u32> {
    x
}
pub fn pass_union(x: dep::Bits) -> dep::Bits {
    x
}
pub fn pass_never(x: dep::Never) -> dep::Never {
    x
}
pub fn pass_collision_module(x: dep::a::B) -> dep::a::B {
    x
}
pub fn pass_collision_ident(x: dep::a__B) -> dep::a__B {
    x
}
pub fn nonprimitive_cell(n: u32) -> u32 {
    let cell = std::cell::Cell::new(Some(n));
    cell.set(Some(0));
    n
}
""")
            (app / "src/main.rs").write_text(
                'fn main() {\n'
                '    for n in [0u32, 7, u32::MAX] {\n'
                '        println!("{} {} {} {} {} {} {} {}", n, app::access_pair(n), app::access_ref(n), app::access_order(n), app::access_computed(n), app::access_overloaded(n), app::access_consuming(n), app::access_mutable(n));\n'
                '    }\n'
                '}\n'
            )
            port = root / "port"
            result = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["make", "pass", "read", "swap", "pass_vec", "swap_vec", "access_pair", "access_ref", "access_order", "access_computed"]:
                self.assertFalse(functions[name].get("todo"), functions[name])
            for name in ["access_consuming", "access_mutable"]:
                self.assertIsNone(functions[name]["todo"], functions[name])
            self.assertTrue(functions["access_drop_temp"]["todo"])
            self.assertIn("custom Drop", functions["pass_drop"]["todo"])
            self.assertIn("union", functions["pass_union"]["todo"])
            # An empty enum is uninhabited: no value can ever exist, so the
            # unit mapping is exact and pass_never translates since the
            # uninhabited-type support landed. A body matching on it stays
            # TODO because Blood cannot express an empty match.
            self.assertIsNone(functions["pass_never"].get("todo"), functions["pass_never"])
            self.assertTrue(functions["nonprimitive_cell"].get("todo"))
            collision = [
                functions[name].get("todo")
                for name in ["pass_collision_module", "pass_collision_ident"]
            ]
            self.assertEqual(
                sum("name collision" in (todo or "") for todo in collision),
                1,
                collision,
            )
            self.assertEqual(sum(todo is None for todo in collision), 1, collision)
            oracle_out = subprocess.check_output(
                ["cargo", "run", "--quiet", "--manifest-path", str(app / "Cargo.toml")],
                text=True,
            )
            oracle = {
                int(line.split()[0]): tuple(map(int, line.split()[1:]))
                for line in oracle_out.splitlines()
                if line.strip()
            }
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn pass(move x: Ext_dep__Owned<u32>)", blood)
            self.assertIn("pub fn swap<T: Copy + std.Storable>(move x: Ext_dep__Pair<T>)", blood)
            (port / "external_test.blood").write_text("""namespace baport

test "noncopy external values move" {
    let x = make(7)
    let y = pass(move x)
    assert y.value == 7 && y.data[0] == 7
    let p = Ext_dep__Pair<u32> { first: 3, second: 9 }
    let q = swap<u32>(move p)
    assert q.first == 9 && q.second == 3
    let xv = Ext_dep__Owned<Vec<u8>> { value: [4, 6], data: [8] }
    let yv = pass_vec(move xv)
    assert yv.value[1] == 6 && yv.data[0] == 8
    let pv = Ext_dep__Pair<Vec<u8>> { first: [1, 2], second: [3, 4] }
    let qv = swap_vec(move pv)
    assert qv.first[1] == 4 && qv.second[0] == 1
}
""")
            with (port / "external_test.blood").open("a") as tests:
                tests.write('\ntest "external dependency accessors equal rust" {\n')
                for value in [0, 7, 4294967295]:
                    tests.write(
                        f"    assert access_pair({value}u32) == {oracle[value][0]}u32\n"
                        + f"    assert access_ref({value}u32) == {oracle[value][1]}u32\n"
                        + f"    assert access_order({value}u32) == {oracle[value][2]}u64\n"
                        + f"    assert access_computed({value}u32) == {oracle[value][3]}u32\n"
                        + f"    assert access_overloaded({value}u32) == {oracle[value][4]}u32\n"
                        + f"    assert access_consuming({value}u32) == {oracle[value][5]}u32\n"
                        + f"    assert access_mutable({value}u32) == {oracle[value][6]}u32\n"
                    )
                tests.write('}\n')
            subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_external_conditional_copy_impls(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "depcopy"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(r"""#![feature(negative_impls)]
use std::marker::PhantomData;
pub struct Conditional<T>(pub T);
impl<T: Copy> Copy for Conditional<T> {}
impl<T: Clone> Clone for Conditional<T> {
    fn clone(&self) -> Self { Self(self.0.clone()) }
}

pub struct Specialized<T>(pub T);
impl Copy for Specialized<i32> {}
impl Clone for Specialized<i32> {
    fn clone(&self) -> Self { *self }
}

pub trait Extra {}
pub struct ExtraBound<T>(pub T);
impl<T: Copy + Extra> Copy for ExtraBound<T> {}
impl<T: Clone + Extra> Clone for ExtraBound<T> {
    fn clone(&self) -> Self { Self(self.0.clone()) }
}
pub trait Bound: Copy {}
#[derive(Clone, Copy)]
pub enum DerivedBound<T: Bound> { Empty, One(T) }
#[derive(Clone, Copy)]
pub struct HasExtra;
impl Extra for HasExtra {}
impl Bound for HasExtra {}

pub struct Negative<T>(pub T);
impl<T: Copy> !Copy for Negative<T> {}

pub struct LifetimeExtra<'a, T>(pub T, pub PhantomData<&'a ()>);
impl<'a, T: Copy + 'static> Copy for LifetimeExtra<'a, T> {}
impl<'a, T: Clone + 'static> Clone for LifetimeExtra<'a, T> {
    fn clone(&self) -> Self { Self(self.0.clone(), PhantomData) }
}
#[derive(Clone, Copy)]
pub struct LifetimeImplied<'a, T: Copy + 'a>(pub T, pub PhantomData<&'a ()>);

pub trait BoundB {}
#[derive(Clone, Copy)]
pub struct MultiBound<T: Bound + BoundB>(pub T);
impl BoundB for HasExtra {}
impl Bound for u8 {}
impl BoundB for u8 {}

pub trait Proj { type Out: Copy; }
#[derive(Clone, Copy)]
pub struct ProjectionHeld<T: Proj>(pub T::Out);
impl Proj for HasExtra { type Out = u8; }

pub trait ProjUnsized { type Out: ?Sized; }
pub struct ProjectionSized<T: ProjUnsized>(pub PhantomData<T::Out>);
impl<T: ProjUnsized + Copy> Copy for ProjectionSized<T> where T::Out: Sized {}
impl<T: ProjUnsized + Copy> Clone for ProjectionSized<T> where T::Out: Sized {
    fn clone(&self) -> Self { *self }
}
impl ProjUnsized for HasExtra { type Out = u8; }
""")
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "appcopy"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndepcopy = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(r"""
use depcopy::{Bound, BoundB, Conditional, DerivedBound, ExtraBound, HasExtra, LifetimeExtra, LifetimeImplied, MultiBound, Negative, ProjectionHeld, ProjectionSized, ProjUnsized, Specialized};
pub fn useit(x: Conditional<u8>) -> Conditional<u8> { x }
pub fn uses(x: Specialized<i32>) -> Specialized<i32> { x }
pub fn usee(x: ExtraBound<HasExtra>) -> ExtraBound<HasExtra> { x }
pub fn used(x: DerivedBound<HasExtra>) -> DerivedBound<HasExtra> { x }
pub fn useneg(x: Negative<u8>) -> Negative<u8> { x }
pub fn usele(x: LifetimeExtra<'static, u8>) -> LifetimeExtra<'static, u8> { x }
pub fn useli(x: LifetimeImplied<'static, u8>) -> LifetimeImplied<'static, u8> { x }
pub fn usemulti(x: MultiBound<HasExtra>) -> MultiBound<HasExtra> { x }
pub fn useproj(x: ProjectionHeld<HasExtra>) -> ProjectionHeld<HasExtra> { x }
pub fn useprojsized(x: ProjectionSized<HasExtra>) -> ProjectionSized<HasExtra> { x }
pub fn usemulti_generic<T: Bound + BoundB>(x: MultiBound<T>) -> MultiBound<T> { x }
""")
            (app / "src/main.rs").write_text(r"""
use depcopy::Conditional;
fn main() {
    let x = Conditional(7u8);
    let y = appcopy::useit(x);
    println!("{} {}", x.0, y.0);
}
""")
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--manifest-path", str(app / "Cargo.toml")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout.split(), ["7", "7"])

            port = root / "port"
            result = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            blood = (port / "port.blood").read_text()
            self.assertIn("@derive(Copy)\npub struct Ext_depcopy__Conditional<T>", blood)
            self.assertIn("@derive(Copy)\npub enum Ext_depcopy__DerivedBound<T>", blood)
            self.assertIn("@derive(Copy)\npub struct Ext_depcopy__LifetimeImplied<T>", blood)
            self.assertIn("@derive(Copy)\npub struct Ext_depcopy__MultiBound<T>", blood)
            self.assertIn("@derive(Copy)\npub struct Ext_depcopy__ProjectionHeld<T, T_Out>", blood)
            self.assertNotIn("@derive(Copy)\npub struct Ext_depcopy__Negative<T>", blood)
            self.assertNotIn("@derive(Copy)\npub struct Ext_depcopy__LifetimeExtra<T>", blood)
            self.assertNotIn("@derive(Copy)\npub struct Ext_depcopy__ProjectionSized<T>", blood)
            self.assertIn("pub fn useneg(move x:", blood)
            self.assertIn("pub fn usemulti_generic<T: Copy + std.Storable>(move x:", blood)
            self.assertIn("pub fn useli(x:", blood)
            self.assertIn("pub fn usemulti(x:", blood)
            self.assertIn("pub fn useproj(x:", blood)
            self.assertNotIn("@derive(Copy)\npub struct Ext_depcopy__Specialized<T>", blood)
            self.assertNotIn("@derive(Copy)\npub struct Ext_depcopy__ExtraBound<T>", blood)
            (port / "copy_test.blood").write_text("""namespace baport

test "conditional external copy value remains readable" {
    let x = Ext_depcopy__Conditional<u8> { field0: 7 }
    let y = useit(x)
    assert x.field0 == 7
    assert y.field0 == 7
    let m = Ext_depcopy__MultiBound<u8> { field0: 9 }
    assert usemulti_generic<u8>(move m).field0 == 9
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "copy_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
