"""Trait witnesses for a local type whose own parameters stay open."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = os.environ.get("BA_ALGORITHMS_CHECKOUT")

ORACLE = """
#[path = "FIELD"]
#[allow(dead_code)]
mod field;
use field::{Field, PrimeField};
fn show<const P: u64>() {
    let mut out: Vec<u64> = Vec::new();
    let mut it = PrimeField::<P>::elements();
    while let Some(x) = it.next() { out.push(x.to_integer()); }
    assert!(it.next().is_none());
    println!("{}", out.iter().map(u64::to_string).collect::<Vec<_>>().join(","));
}
fn main() { show::<2>(); show::<3>(); show::<7>(); show::<13>(); show::<101>(); }
"""

LOCAL = """
pub trait Shape { const SIDES: u32; fn scale(self, by: u32) -> Self; fn twice(self) -> Self where Self: Sized { self.scale(2) } }
pub struct Poly<const N: u32> { size: u32 }
impl<const N: u32> Shape for Poly<N> {
    const SIDES: u32 = N;
    fn scale(self, by: u32) -> Self { Poly { size: self.size.wrapping_mul(by).wrapping_add(N) } }
}
pub fn total<S: Shape>(shape: S) -> S { let n = S::SIDES; shape.scale(n).twice() }
pub fn grow<const N: u32>(size: u32) -> Poly<N> { total(Poly::<N> { size }) }

pub trait Pick { fn pick(&self) -> u32; }
pub struct Pair<A> { a: A }
impl Pick for Pair<u8> { fn pick(&self) -> u32 { 8 } }
impl Pick for Pair<u16> { fn pick(&self) -> u32 { 16 } }
pub fn picked<P: Pick>(value: &P) -> u32 { value.pick() }
pub fn both(a: Pair<u8>, b: Pair<u16>) -> u32 { picked(&a) + picked(&b) }
"""


def native(port, root, text, count):
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    (port / "witness_test.blood").write_text("namespace baport\n" + text)
    subprocess.run(["blood", "check", "--all-errors", "--db", root / "check.db"], cwd=port, env=env, check=True)
    result = subprocess.run(
        ["blood", "test", "--engine", "native", "witness_test.blood", "--db", root / "test.db"],
        cwd=port, env=env, capture_output=True, text=True)
    output = result.stdout + result.stderr
    assert re.search(rf"executed={count} passed={count} failed=0 skipped=0 refused=0", output), output


def translate(source, port):
    subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
    return {f["name"]: f["todo"] for f in json.loads((port / "translation.json").read_text())["functions"]}


def rust(root, text):
    (root / "oracle.rs").write_text(text)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-A", "warnings",
                    root / "oracle.rs", "-o", root / "oracle"], check=True)
    return subprocess.check_output([root / "oracle"], text=True).splitlines()


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc")
class GenericLocalWitness(unittest.TestCase):
    def setUp(self):
        holder = tempfile.TemporaryDirectory()
        self.addCleanup(holder.cleanup)
        self.root = Path(holder.name)
        self.port = self.root / "port"

    def test_const_parameter_witness(self):
        (self.root / "local.rs").write_text(LOCAL)
        todo = translate(self.root / "local.rs", self.port)
        self.assertIsNone(todo["grow"], todo)
        code = (self.port / "port.blood").read_text()
        self.assertEqual(len(re.findall(r"(?m)^impl<N: BaConst_u32> .* for Poly<N> \{", code)), 1)
        self.assertNotRegex(code, r"(?m)^impl<A[^>]*> .* for Pair<A>")
        lines = rust(self.root, LOCAL + 'fn main() { println!("{} {} {}", grow::<3>(5).size, grow::<0>(9).size, grow::<4000000000>(7).size); }')
        sizes = lines[0].split()
        tests = []
        for index, (n, size) in enumerate([(3, 5), (0, 9), (4000000000, 7)]):
            tests.append(f"""struct N{index} {{ }}
impl BaConst_u32 for N{index} {{ fn value() -> u32 {{ {n} }} }}
test "grow {index}" {{ let p: Poly<N{index}> = grow<N{index}>({size}u32)
    assert p.size == {sizes[index]}u32 }}""")
        native(self.port, self.root, "\n".join(tests), 3)

    @unittest.skipUnless(CHECKOUT and shutil.which("rustup"), "requires the pinned TheAlgorithms checkout")
    def test_prime_field_elements(self):
        checkout = Path(CHECKOUT)
        rows = rust(self.root, ORACLE.replace("FIELD", (checkout / "src/math/field.rs").as_posix()))
        todo = translate(checkout / "Cargo.toml", self.port)
        name = "math__field__PrimeFieldElementsIter_P__next"
        self.assertIsNone(todo[name])
        tests = []
        for p, row in zip([2, 3, 7, 13, 101], rows, strict=True):
            tests.append(f"""struct P{p} {{ }}
impl BaConst_u64 for P{p} {{ fn value() -> u64 {{ {p} }} }}
test "elements {p}" {{
    let it: PrimeFieldElementsIter<P{p}> = math__field__PrimeField_P__elements<P{p}>()
    let expected: Vec<u64> = [{row}]
    for want in expected {{
        let value: PrimeField<P{p}> = match move {name}<P{p}>(mut it) {{ .None => {{ assert false }}, .Some(x) => x }}
        assert math__field__PrimeField_P__to_integer<P{p}>(value) == want
    }}
    assert {name}<P{p}>(mut it) is .None
}}""")
        native(self.port, self.root, "\n".join(tests), 5)


if __name__ == "__main__":
    unittest.main()
