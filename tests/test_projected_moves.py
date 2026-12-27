import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
pub trait Supply {
    type Item;
    fn take(&mut self) -> Self::Item;
}
pub trait Apply<T> {
    type Out;
    fn apply(&mut self, input: T) -> Self::Out;
}
pub fn forward<'a, S: Supply, A: Apply<S::Item>>(s: &'a mut S, a: &mut A) -> A::Out {
    a.apply(s.take())
}
pub fn through<'a, S: Supply, A: Apply<S::Item>>(s: &'a mut S, a: &mut A) -> A::Out {
    forward(s, a)
}
#[derive(Clone, Copy)]
pub struct Counter { pub n: u32 }
impl Supply for Counter {
    type Item = u32;
    fn take(&mut self) -> u32 { self.n += 1; self.n }
}
#[derive(Clone, Copy)]
pub struct Accum { pub n: u32 }
impl Apply<u32> for Accum {
    type Out = u32;
    fn apply(&mut self, input: u32) -> u32 { self.n = self.n * 10 + input; self.n }
}
pub fn twice(s: &mut Counter, a: &mut Accum) -> u32 {
    let first = forward(s, a);
    first + through(s, a)
}
pub struct Resource { pub n: u32 }
impl Drop for Resource { fn drop(&mut self) { panic!() } }
pub fn pass<T>(x: T) -> T { x }
pub fn rejected(x: Resource) -> Resource { pass(x) }
pub struct Token { pub n: u32 }
pub struct Source { pub n: u32 }
pub struct Sink { pub n: u32 }
impl Supply for Source {
    type Item = Token;
    fn take(&mut self) -> Token { self.n += 1; Token { n: self.n } }
}
impl Apply<Token> for Sink {
    type Out = Token;
    fn apply(&mut self, input: Token) -> Token {
        self.n = self.n * 10 + input.n;
        input
    }
}
pub trait Packed<T> {
    type Result;
}
pub fn nested<S: Supply, A: Packed<Option<S::Item>>>(a: A::Result) -> A::Result { a }
"""

ORACLE = """
fn main() {
    let mut s = Counter { n: 0 };
    let mut a = Accum { n: 0 };
    assert_eq!(forward(&mut s, &mut a), 1);
    assert_eq!(through(&mut s, &mut a), 12);
    assert_eq!(forward(&mut s, &mut a), 123);
    assert_eq!(through(&mut s, &mut a), 1234);
    assert_eq!(twice(&mut s, &mut a), 135801);
    assert_eq!((s.n, a.n), (6, 123456));

    let mut s = Source { n: 0 };
    let mut a = Sink { n: 0 };
    let x = forward(&mut s, &mut a);
    let y = through(&mut s, &mut a);
    assert_eq!((x.n, y.n, s.n, a.n), (1, 2, 2, 12));
}
"""

# The generic trait ABI is public. Supply its parameterized impls by
# forwarding to the translated concrete methods.
DIRECT = """
namespace baport

impl BaTrait_Apply<u32, u32> for Accum {
    fn apply_T(mut this: Accum, move input: u32) -> u32 { Accum_apply(mut this, input) }
}

test "apply an owned item twice" {
    let s = Counter { n: 0 }
    let a = Accum { n: 0 }
    assert forward<u32, Counter, u32, Accum>(mut s, mut a) == 1
    assert through<u32, Counter, u32, Accum>(mut s, mut a) == 12
    assert forward__Counter_Accum(mut s, mut a) == 123
    assert through__Counter_Accum(mut s, mut a) == 1234
    assert twice(mut s, mut a) == 135801
    assert s.n == 6
    assert a.n == 123456
}

impl BaTrait_Apply<Token, Token> for Sink {
    fn apply_T(mut this: Sink, move input: Token) -> Token { Sink_apply(mut this, move input) }
}

test "forward a noncopy token" {
    let s = Source { n: 0 }
    let a = Sink { n: 0 }
    let x = forward<Token, Source, Token, Sink>(mut s, mut a)
    let y = through<Token, Source, Token, Sink>(mut s, mut a)
    assert x.n == 1
    assert y.n == 2
    assert a.n == 12
    assert s.n == 2
}
"""


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class ProjectedMoves(unittest.TestCase):
    def test_associated_input_moves_once_and_receivers_can_be_reused(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "moves.rs"
            port = root / "port"
            source.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", "+" + TOOLCHAIN, source, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True)
            source.write_text(SOURCE)
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", source, port],
                check=True, stdout=subprocess.PIPE,
            )
            generated = (port / "port.blood").read_text()
            self.assertIn("A: BaTrait_Apply<S_Item, A_Out>", generated)
            self.assertIn("BaTrait_Apply.apply_T(mut a, move BaTrait_Supply.take(mut s))", generated)
            self.assertRegex(generated, r"// TODO nested .*unsupported type")
            self.assertRegex(generated, r"// TODO rejected .*Resource")
            (port / "direct_test.blood").write_text(DIRECT)
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("executed=2 passed=2", result.stdout)


if __name__ == "__main__":
    unittest.main()
