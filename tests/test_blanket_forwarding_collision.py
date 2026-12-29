"""Unique-blanket forwarding collision: distinct rustc implementors erasing
to the same blood type.

`Wrap<u64>` and `Wrap<usize>` are distinct rustc types but erase to the same
blood implementor (`usize` erases to `u64`).

RESOLUTION OF THE ORIGINAL CONSERVATIVE HYPOTHESIS (test never passed
anywhere, written in the edf8fff3 era expecting both instantiations to be
refused): the hypothesis was wrong, demonstrated empirically on blood
0.0.23. The translated package is fully monomorphic at every instantiated
call site — instances dispatch instance-to-instance, never through the
witness — so no forwarding row is needed for validity and none is emitted
for the colliding name (the collision suppression in
unique_blanket_forwarding_impls already excludes mixed-rustc-type groups).
Blood accepts the result with zero diagnostics and the per-type dispatch is
exactly what rustc monomorphization produces: total__Wrap_usize_ uses the
usize instance of next, total__Wrap_u64_ the u64 one. Refusing the drives
would reject correct translations.

Soundness of the asymmetric case (exactly one viable rustc type): the row
for the surviving type is emitted and covers exactly it. Values of the
other rustc type can never reach that row through translated code: every
dispatch of a trait method on the failing type needs its own instances,
which do not exist because the type's operation chain is untranslatable,
and composition with u64-typed paths is a type error in any Rust source
the translator can receive — blood-level type erasure inherits safety from
the rustc type system. Validation additionally compares the rustc types
(region-erased), so a witness requirement for the failing type refuses.

What these tests pin:
1. symmetric: both drives translate, no forwarding row for the colliding
   blood name, control implementor keeps its row, blood check zero
   diagnostics, native bitwise agreement with the cargo oracle.
2. asymmetric: exactly the viable rustc type receives the row, its drive
   translates, the other stays an honest TODO, blood check clean.
"""
import json
import os
import pathlib
import shutil
import struct
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

POINTER_BITS = struct.calcsize("P") * 8
# Blood erases usize to u64 unconditionally; the collision pair
# (usize, u64) is width-matched only on 64-bit targets.
WIDTH_TYPE = "u64" if POINTER_BITS == 64 else None

COLLISION_CRATE_TEMPLATE = """
pub trait Tools: Iterator {
    fn total(mut self) -> u32
    where
        Self: Sized,
    {
        let mut s = 0u32;
        while let Some(_) = self.next() { s += 1; }
        s
    }
}
impl<T: Iterator> Tools for T {}

pub struct Wrap<T> { pub pos: u32, pub len: u32, pub tag: T }
impl<T> Iterator for Wrap<T> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn total_generic<I: Tools<Item = u32>>(it: I) -> u32 { it.total() }

pub fn drive_collision_wide(len: u32) -> u32 {
    total_generic(Wrap::<{wide}> { pos: 0, len, tag: 0 })
}

pub fn drive_collision_usize(len: u32) -> u32 {
    total_generic(Wrap::<usize> { pos: 0, len, tag: 0 })
}

pub struct Plain { pub pos: u32, pub len: u32 }

impl Iterator for Plain {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn drive_control(len: u32) -> u32 {
    total_generic(Plain { pos: 0, len })
}
"""

ASYMMETRIC_CRATE = """
pub trait Tools: Iterator {
    fn total(mut self) -> u32
    where
        Self: Sized,
    {
        let mut s = 0u32;
        while let Some(_) = self.next() { s += 1; }
        s
    }
}
impl<T: Iterator> Tools for T {}

pub trait Required { fn helper(&self) -> u32; }

unsafe extern "C" { fn ffi_missing_symbol() -> u32; }

pub struct Wrap<T> { pub pos: u32, pub len: u32, pub tag: T }
impl Required for u64 {
    fn helper(&self) -> u32 { 1 }
}
impl Required for usize {
    fn helper(&self) -> u32 { unsafe { ffi_missing_symbol() } }
}
impl<T: Required> Iterator for Wrap<T> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        let _h = self.tag.helper();
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn total_generic<I: Tools<Item = u32>>(it: I) -> u32 { it.total() }

pub fn drive_wide(len: u32) -> u32 {
    total_generic(Wrap::<u64> { pos: 0, len, tag: 0 })
}

pub fn drive_usize(len: u32) -> u32 {
    total_generic(Wrap::<usize> { pos: 0, len, tag: 0 })
}
"""




DIVERGENT_CRATE = """
pub trait Tools: Iterator {
    fn total(mut self) -> u32
    where
        Self: Sized,
    {
        let mut s = 0u32;
        while let Some(_) = self.next() { s += 1; }
        s
    }
}
impl<T: Iterator> Tools for T {}

pub trait Step { fn step() -> u32; }
impl Step for u64 { fn step() -> u32 { 1 } }
impl Step for usize { fn step() -> u32 { 2 } }

pub struct Wrap<T> { pub pos: u32, pub len: u32, pub tag: T }
impl<T: Step> Iterator for Wrap<T> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        let step = T::step();
        if self.pos < self.len { self.pos += step; Some(self.pos) } else { None }
    }
}

pub fn total_generic<I: Tools<Item = u32>>(it: I) -> u32 { it.total() }

// Both rustc types are fully reachable: construction, iteration and
// observation all translate for each. Only the u64 chain ever reaches
// the blanket method total.
pub fn drive_wide_total(len: u32) -> u32 {
    total_generic(Wrap::<u64> { pos: 0, len, tag: 0 })
}

pub fn drive_usize_walk(len: u32) -> u32 {
    let mut it = Wrap::<usize> { pos: 0, len, tag: 0usize };
    let mut count = 0u32;
    while let Some(v) = it.next() {
        count += 1;
        let _ = v;
    }
    count
}

pub fn drive_wide_walk(len: u32) -> u32 {
    let mut it = Wrap::<u64> { pos: 0, len, tag: 0u64 };
    let mut count = 0u32;
    while let Some(v) = it.next() {
        count += 1;
        let _ = v;
    }
    count
}

pub fn drive_usize_observe(len: u32) -> u32 {
    let it = Wrap::<usize> { pos: 0, len, tag: 0usize };
    it.pos + it.len
}
"""


def translate(src: str):
    tmp = pathlib.Path(tempfile.mkdtemp())
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
        capture_output=True,
    )
    return (out / "port.blood").read_text(), out


def blood_check(out):
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
    result = subprocess.run(
        [str(blood), "check", "--json", "--all-errors", "port.blood"],
        capture_output=True, text=True, cwd=out, env=env,
    )
    try:
        data = json.loads(result.stdout)
    except Exception:
        return False, result.stdout + result.stderr
    return data.get("ok") and not data.get("diagnostics"), result.stdout[-400:]


def native(out, body):
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
    test = out / "oracle_test.blood"
    test.write_text(body)
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    return subprocess.run(
        [str(blood), "test", "--engine", "native", "oracle_test.blood"],
        capture_output=True, text=True, cwd=out, env=env,
    )


class BlanketForwardingCollisionTest(unittest.TestCase):
    def test_symmetric_monomorphic_sound(self):
        if WIDTH_TYPE is None:
            raise unittest.SkipTest("unsupported target pointer width")
        port, out = translate(COLLISION_CRATE_TEMPLATE.replace("{wide}", WIDTH_TYPE))
        wide = WIDTH_TYPE
        # Both rustc instances exist and erase to the same blood type.
        self.assertIn(f"pub fn total__Wrap_{wide}_(move this: Wrap<u64>) -> u32 {{", port)
        self.assertIn("pub fn total__Wrap_usize_(move this: Wrap<u64>) -> u32 {", port)
        # Per-type dispatch preserved: each instance uses its own next.
        self.assertIn("Wrap_T__next__usize", port)
        # No forwarding row for the colliding blood name.
        self.assertNotIn(f"impl BaTrait_Tools for Wrap<{WIDTH_TYPE}>", port)
        # Fully monomorphic dispatch is correct: both drives translate.
        self.assertNotIn("TODO drive_collision_wide", port)
        self.assertNotIn("TODO drive_collision_usize", port)
        # The non-colliding control keeps the forwarding impl and translates.
        self.assertIn("impl BaTrait_Tools for Plain {", port)
        self.assertNotIn("TODO drive_control", port)
        ok, detail = blood_check(out)
        self.assertTrue(ok, detail)

    def test_symmetric_native_oracle(self):
        if WIDTH_TYPE is None:
            raise unittest.SkipTest("unsupported target pointer width")
        port, out = translate(COLLISION_CRATE_TEMPLATE.replace("{wide}", WIDTH_TYPE))
        if "TODO drive_collision" in port:
            self.skipTest("drives untranslated")
        # total counts the items: drive(len) == len for len in 0,1,5.
        asserts = "".join(
            f"    assert baport.drive_collision_wide({n}u32) == {n}u32\n"
            f"    assert baport.drive_collision_usize({n}u32) == {n}u32\n"
            f"    assert baport.drive_control({n}u32) == {n}u32\n"
            for n in (0, 1, 5)
        )
        result = native(out, 'test "collision oracle" {\n' + asserts + "}\n")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


class BlanketForwardingAsymmetricTest(unittest.TestCase):
    def test_exactly_one_viable_type_validates(self):
        if WIDTH_TYPE is None:
            raise unittest.SkipTest("unsupported target pointer width")
        port, out = translate(ASYMMETRIC_CRATE)
        # REVISED UNDER TYPE-BASED COLLISION DETECTION: the row is no
        # longer emitted here. The earlier demand-based analysis emitted
        # it because Wrap<usize> never had a demanded total instance, but
        # that analysis could not prove usize-Wrap values unreachable in
        # translated code: the struct constructor erases identically and
        # non-generic functions carry no instance-key type information to
        # scan. Since any usize-Wrap value reaching the witness row would
        # silently acquire u64 semantics, the sound rule is type-based
        # suppression: distinct rustc types erasing to one implementor
        # cost the row, however the row was going to be used. The loss is
        # only witness-level composition — the monomorphic chain still
        # translates drive_wide instance-to-instance, and the measured
        # coverage on the ten real crates is unchanged.
        self.assertNotIn("impl BaTrait_Tools for Wrap<u64>", port)
        self.assertIn("pub fn drive_wide(len: u32) -> u32 {", port)
        self.assertNotIn("TODO drive_wide", port)
        # The usize instantiation is a different rustc type whose instance
        # never lowered: its translation stays an honest TODO.
        self.assertIn("TODO drive_usize", port)
        ok, detail = blood_check(out)
        self.assertTrue(ok, detail)



class BlanketForwardingBothReachableTest(unittest.TestCase):
    """Asymmetric demand with both rustc types reachable and divergent
    per-type next semantics: usize steps by 2, u64 by 1. Only the u64
    chain reaches the blanket method. If a single erasure-level row were
    emitted and shared, one of the two divergent behaviors would leak
    into the other type — the native oracle detects it bitwise."""

    def test_both_reachable_divergent(self):
        if WIDTH_TYPE is None:
            raise unittest.SkipTest("unsupported target pointer width")
        port, out = translate(DIVERGENT_CRATE)
        # No erasure-level row may name the colliding implementor: the
        # rustc implementors disagree, so any shared row is unsound.
        self.assertNotIn("impl BaTrait_Tools for Wrap<u64>", port)
        self.assertNotIn("impl BaTrait_std_iter_Iterator for Wrap<u64>", port)
        ok, detail = blood_check(out)
        self.assertTrue(ok, detail)
        if "TODO drive_wide_total" in port or "TODO drive_usize_walk" in port or "TODO drive_wide_walk" in port:
            self.skipTest("drives untranslated — honest refusal is sound")
        # u64 next steps by 1: walk(len) == len. usize steps by 2:
        # walk(len) == ceil(len / 2). total counts pulls: ceil((len+1)/1)-1.
        def ceil_div(a, b):
            return (a + b - 1) // b
        asserts = "".join(
            f"    assert baport.drive_wide_walk({n}u32) == {n}u32\n"
            f"    assert baport.drive_usize_walk({n}u32) == {ceil_div(n, 2)}u32\n"
            f"    assert baport.drive_usize_observe({n}u32) == {n}u32\n"
            f"    assert baport.drive_wide_total({n}u32) == {n}u32\n"
            for n in (0, 1, 4, 5)
        )
        result = native(out, 'test "divergent oracle" {\n' + asserts + "}\n")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":

    unittest.main()
