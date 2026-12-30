import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Pair<T>(pub [T; 2]);
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Triple<T> { pub data: [T; 3] }

pub trait Rows: Sized {
    type Word;
    fn groups(src: &[Self::Word]) -> &[Self];
    fn elements(src: &[Self]) -> &[Self::Word];
}
impl<T: Copy> Rows for Pair<T> {
    type Word = T;
    fn groups(src: &[T]) -> &[Pair<T>] {
        let n = src.len() / 2;
        unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Pair<T>, n) }
    }
    fn elements(src: &[Pair<T>]) -> &[T] {
        let n = src.len() * 2;
        unsafe { std::slice::from_raw_parts(src.as_ptr() as *const T, n) }
    }
}
impl<T: Copy> Rows for Triple<T> {
    type Word = T;
    fn groups(src: &[T]) -> &[Triple<T>] {
        unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Triple<T>, src.len() / 3) }
    }
    fn elements(src: &[Triple<T>]) -> &[T] {
        unsafe { std::slice::from_raw_parts(src.as_ptr() as *const T, src.len() * 3) }
    }
}
pub fn pairs(src: &[u8]) -> &[Pair<u8>] { Pair::groups(src) }
pub fn read_pair(src: &[u8]) -> u8 { Pair::elements(pairs(src))[3] }
pub fn triples(src: &[u16]) -> &[Triple<u16>] { Triple::groups(src) }
pub fn read_triple(src: &[u16]) -> u16 { Triple::elements(triples(src))[4] }
"""

UNPROVEN = r"""
#[derive(Clone, Copy)]
pub struct Unspecified<T>(pub [T; 2]);

pub fn layout<T: Copy>(src: &[T]) -> &[Unspecified<T>] {
    unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Unspecified<T>, src.len() / 2) }
}
pub fn count<T: Copy>(src: &[T]) -> &[Pair<T>] {
    let len = src.len() / 3;
    unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Pair<T>, len) }
}
pub fn origin<'a>(src: &'a [u8], other: &[u8]) -> &'a [Pair<u8>] {
    let len = other.len() / 2;
    unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Pair<u8>, len) }
}
pub fn mutable<T: Copy>(src: &mut [T]) -> &mut [Pair<T>] {
    let len = src.len() / 2;
    unsafe { std::slice::from_raw_parts_mut(src.as_mut_ptr() as *mut Pair<T>, len) }
}
pub fn checked<T: Copy>(src: &mut [T]) -> &mut Pair<T> {
    assert_eq!(src.len(), 2);
    unsafe { &mut *(src.as_mut_ptr() as *mut Pair<T>) }
}
pub fn wrong_width<T: Copy>(src: &mut [T]) -> &mut Pair<T> {
    assert_eq!(src.len(), 3);
    unsafe { &mut *(src.as_mut_ptr() as *mut Pair<T>) }
}
pub fn message<T: Copy>(src: &mut [T]) -> &mut Pair<T> {
    assert_eq!(src.len(), 2, "{}", { println!("effect"); 1 });
    unsafe { &mut *(src.as_mut_ptr() as *mut Pair<T>) }
}
pub fn wrong_count<T: Copy>(src: &mut [T]) -> &mut [Pair<T>] {
    unsafe { std::slice::from_raw_parts_mut(src.as_mut_ptr() as *mut Pair<T>, src.len() / 3) }
}
pub fn wrong_layout<T: Copy>(src: &mut [T]) -> &mut [Unspecified<T>] {
    unsafe { std::slice::from_raw_parts_mut(src.as_mut_ptr() as *mut Unspecified<T>, src.len() / 2) }
}
pub fn side_effect<T: Copy>(src: &mut [T]) -> &mut [Pair<T>] {
    src.reverse();
    unsafe { std::slice::from_raw_parts_mut(src.as_mut_ptr() as *mut Pair<T>, src.len() / 2) }
}
pub fn noncopy<T>(src: &[T]) -> &[Pair<T>] {
    let len = src.len() / 2;
    unsafe { std::slice::from_raw_parts(src.as_ptr() as *const Pair<T>, len) }
}
"""

ORACLE = r"""
fn main() {
    let a = [99, 2, 255, 7, 9];
    let b = [0, 300, 511, 129, 65535, 99, 101, 125];
    std::panic::set_hook(Box::new(|_| {}));
    assert!(std::panic::catch_unwind(|| read_pair(&a[..3])).is_err());
    for len in [1, 3] {
        assert!(std::panic::catch_unwind(|| { checked(&mut vec![1u8; len]); }).is_err());
    }
    assert!(std::panic::catch_unwind(|| { mutable(&mut [1, 2, 3])[1] = Pair([4, 5]); }).is_err());
    println!("{:?}", Pair::elements(pairs(&a)));
    println!("{:?}", Triple::elements(triples(&b)));
    println!("{} {}", read_pair(&a), read_triple(&b));
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ArrayRegroup(unittest.TestCase):
    def test_shared_prefix_and_forwarders(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "groups.rs"
        source.write_text(SOURCE + UNPROVEN)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port,
                       check=True, stdout=subprocess.DEVNULL)
        report = json.loads((port / "translation.json").read_text())
        self.assertEqual({f["name"] for f in report["functions"] if f["todo"]},
                         {"layout", "count", "origin", "noncopy", "wrong_width", "message",
                          "wrong_count", "wrong_layout", "side_effect"})

        oracle = root / "oracle.rs"
        oracle.write_text(SOURCE + UNPROVEN + ORACLE)
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021",
                        oracle, "-o", root / "oracle"], check=True)
        pair, triple, reads = subprocess.check_output([root / "oracle"], text=True).splitlines()
        first, last = reads.split()
        tests = []
        for name, field, ty, width, data, expected, read in [
            ("Pair", "field0", "u8", 2, [99, 2, 255, 7, 9], json.loads(pair), first),
            ("Triple", "data", "u16", 3, [0, 300, 511, 129, 65535, 99, 101, 125],
             json.loads(triple), last),
        ]:
            method = f"{name}_T__"
            tests.append(f"""test "{name} shared prefix" {{
    let src: Vec<{ty}> = {data}
    let direct = {method}groups<{ty}>(src[..])
    let special = {method}groups__{ty}(src[..])
    let forwarded = {name.lower()}s(src[..])
    let flat = {method}elements<{ty}>(direct[..])
    let values = {method}elements__{ty}(special[..])
    assert read_{name.lower()}(src[..]) == {read}{ty}
    assert {method}groups<{ty}>(src[0..0]).len() == 0u64
    assert {method}groups<{ty}>(src[0..1]).len() == 0u64""")
            for seq in ["direct", "special", "forwarded"]:
                tests.append(f"    assert {seq}.len() == {len(expected) // width}u64")
                for i, x in enumerate(expected):
                    item = f"{seq}[{i // width}].{field}[{i % width}]"
                    tests.append(f"    assert {item} == {x}{ty}")
            for seq in ["flat", "values"]:
                tests.append(f"    assert {seq}.len() == {len(expected)}u64")
                for i, x in enumerate(expected):
                    tests.append(f"    assert {seq}[{i}] == {x}{ty}")
            tests.append("}")
        cases = port / "groups_test.blood"
        cases.write_text("namespace baport\n" + "\n".join(tests) + "\n")
        self.native(port, 2, 0)
        cases.write_text("""namespace baport
test "incomplete pair is excluded" {
    let src: Vec<u8> = [99, 2, 255]
    let value = read_pair(src[..])
}
""")
        self.native(port, 0, 1)
        for size in (1, 3):
            cases.write_text(f"""namespace baport
test "bad row length" {{
    let src: Vec<u8> = {[1] * size}
    let row = checked<u8>(mut src[..])
    assert row.length == 1u64
}}
""")
            self.native(port, 0, 1)
        cases.write_text("""namespace baport
test "partial last pair" {
    let src: Vec<u8> = [1, 2, 3]
    let pairs = mutable<u8>(mut src[..])
    assert baGet_mutable<u8>(pairs, 1).field0[0] == 4u8
}
""")
        self.native(port, 0, 1)
        cases.write_text("""namespace baport
test "cannot replace the borrowed vector" {
    let src: Vec<u8> = [1, 2, 3]
    let pairs = mutable<u8>(mut src[..])
    src = [4, 5]
    assert baGet_mutable<u8>(pairs, 0).field0[0] == 1u8
}
""")
        result = subprocess.run(["blood", "check", "--db", root / "alias.db"],
                                cwd=port, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("live_view", result.stdout + result.stderr)

    def native(self, port, passed, failed):
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode == 0, failed == 0, output)
        self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                      "skipped=0 refused=0", output, output[:1500])
