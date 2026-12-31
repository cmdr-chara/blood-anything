import json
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

SOURCE = """
pub trait Channels: Copy {
    type Item: Copy;
    fn apply<F: FnMut(Self::Item) -> Self::Item>(&mut self, f: F);
    fn zip<F: FnMut(Self::Item, Self::Item) -> Self::Item>(&mut self, b: &Self, f: F);
    fn split<F: FnMut(Self::Item) -> Self::Item, G: FnMut(Self::Item) -> Self::Item>(
        &mut self, f: F, g: G,
    );
    fn mapped<F: FnMut(Self::Item) -> Self::Item>(&self, f: F) -> Self {
        let mut copy = *self;
        copy.apply(f);
        copy
    }
    fn combined<F: FnMut(Self::Item, Self::Item) -> Self::Item>(&self, b: &Self, f: F) -> Self {
        let mut copy = *self;
        copy.zip(b, f);
        copy
    }
    fn separate<F: FnMut(Self::Item) -> Self::Item, G: FnMut(Self::Item) -> Self::Item>(
        &self, f: F, g: G,
    ) -> Self {
        let mut copy = *self;
        copy.split(f, g);
        copy
    }
}

#[derive(Clone, Copy)]
pub struct Pair<T>(pub T, pub T);

impl<T: Copy> Channels for Pair<T> {
    type Item = T;
    fn apply<F: FnMut(T) -> T>(&mut self, mut f: F) {
        self.1 = f(self.1);
        let value = f(self.0);
        self.0 = f(value);
    }
    fn zip<F: FnMut(T, T) -> T>(&mut self, b: &Self, mut f: F) {
        self.0 = f(self.0, b.1);
        self.1 = f(self.1, b.0);
    }
    fn split<F: FnMut(T) -> T, G: FnMut(T) -> T>(&mut self, mut f: F, mut g: G) {
        self.0 = f(self.0);
        self.1 = g(self.1);
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class ForwardedCallbacks(unittest.TestCase):
    def command(self, *cmd, cwd):
        result = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def translate(self, root, source):
        (root / "case.rs").write_text(source)
        self.command(sys.executable, SKILL / "scripts/ba.py", "translate",
                     "--rustc", "case.rs", "port", cwd=root)
        self.command("blood", "check", cwd=root / "port")
        return (root / "port/port.blood").read_text()

    def test_function_item_instances_preserve_dispatch_and_argument_effects(self):
        source = """
pub fn apply<T: Copy, F: FnMut(T) -> T>(x: T, mut f: F) -> T {
    let a = f(x);
    f(a)
}
pub fn inc(x: i32) -> i32 { x + 1 }
pub fn dec(x: i32) -> i32 { x - 1 }
pub fn more(x: i32) -> i32 { apply(x, inc) }
pub fn less(x: i32) -> i32 { apply(x, dec) }
pub fn wrap(x: i32) -> i32 { more(x) }
pub fn effect(x: i32, n: &mut u32) -> i32 { apply(x, { *n += 1; inc }) }
pub fn effect_wrap(x: i32, n: &mut u32) -> i32 { effect(x, n) }
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, source)
            port = root / "port"
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"effect", "effect_wrap"})
            items = [f for f in report["instances"] if f["rust"] == "apply"]
            self.assertEqual(len(items), 2)
            self.assertTrue(all(not f["todo"] for f in items))
            (root / "oracle.rs").write_text(source + """
fn main() {
    for x in [-17, 0, 33] {
        let mut n = 0;
        assert_eq!(effect_wrap(x, &mut n), more(x));
        assert_eq!(n, 1);
        println!("{} {} {} {}", x, more(x), less(x), wrap(x));
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = ["namespace baport"]
            for line in expected.splitlines():
                x, more, less, wrap = line.split()
                checks.append(f"""
test "function items {x}" {{
    let x = {x}i32
    assert apply<i32>(move x, inc) == {more}
    assert apply<i32>(move x, dec) == {less}
    assert more(x) == {more}
    assert less(x) == {less}
    assert wrap(x) == {wrap}
}}""")
            (port / "items_test.blood").write_text("\n".join(checks) + "\n")
            native = self.command("blood", "test", "--engine", "native", "--db", root / "native.db", cwd=port)
            self.assertIn("listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", native)

    def test_concrete_copy_keeps_original_and_checks_receiver(self):
        # The default calls apply twice on the first component. Its input
        # must still be readable after two independent transformations.
        source = SOURCE + """
pub fn concrete(n: i32, shift: i32) -> (i32, i32, i32, i32, i32) {
    let v = Pair(n, 7);
    let a = v.mapped(|b| b + shift);
    let b = v.separate(|x| x + shift, |y| y * 3);
    (v.0, a.0, a.1, b.0, b.1)
}
pub fn temporary(n: i32) -> Pair<i32> {
    Pair(n, 7).mapped(|v| v + 1)
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, source)
            report = json.loads((root / "port/translation.json").read_text())
            todos = {item["rust"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["concrete"])
            self.assertEqual(todos["temporary"], "unresolved callback default witness")
            (root / "oracle.rs").write_text(source + """
fn main() {
    for n in [-17, 0, 33] {
        let (x, a, b, c, d) = concrete(n, 5);
        println!("{n} {x} {a} {b} {c} {d}");
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            rows = self.command(root / "oracle", cwd=root).splitlines()
            checks = ["namespace baport"]
            for row in rows:
                n, *values = row.split()
                checks.append(f'test "owned callback copy {n}" {{')
                checks.append(f'    let result = concrete({n}i32, 5i32)')
                for index, value in enumerate(values):
                    checks.append(f'    assert result.{index} == {value}i32')
                checks.append("}")
            (root / "port/concrete_test.blood").write_text("\n".join(checks) + "\n")
            native = self.command("blood", "test", "--engine", "native", "--db", root / "db", cwd=root / "port")
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native)

    def test_direct_generic_rust_oracle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, SOURCE)
            (root / "oracle.rs").write_text(SOURCE + """
fn main() {
    for n in [-17, 0, 33] {
        let x = Pair(n, 7);
        let a = x.mapped(|v| v + 5);
        let b = a.combined(&x, |v, w| v - w);
        let c = b.separate(|v| v * 3, |v| v + 4);
        println!("{} {} {} {} {} {} {}", n, a.0, a.1, b.0, b.1, c.0, c.1);
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = """
namespace baport

impl BaTrait_Channels<i32> for Pair<i32> {
    fn apply(mut p: Self, f: (i32) -> i32) { Pair_T__apply<i32>(mut p, f) }
    fn zip(mut p: Self, b: Self, f: (i32, i32) -> i32) { Pair_T__zip<i32>(mut p, b, f) }
    fn split(mut p: Self, f: (i32) -> i32, g: (i32) -> i32) { Pair_T__split<i32>(mut p, f, g) }
}
"""
            for line in expected.splitlines():
                n, a0, a1, b0, b1, c0, c1 = line.split()
                checks += f"""
test "callback defaults {n}" {{
    let x = Pair<i32> {{ field0: {n}, field1: 7 }}
    let a = mapped<i32, Pair<i32>>(move x, {{ (v: i32) -> i32 => v + 5 }})
    let b = combined<i32, Pair<i32>>(move a, x, {{ (v: i32, w: i32) -> i32 => v - w }})
    let c = separate<i32, Pair<i32>>(move b, {{ (v: i32) -> i32 => v * 3 }}, {{ (v: i32) -> i32 => v + 4 }})
    assert x.field0 == {n} && x.field1 == 7
    assert a.field0 == {a0} && a.field1 == {a1}
    assert b.field0 == {b0} && b.field1 == {b1}
    assert c.field0 == {c0} && c.field1 == {c1}
}}
"""
            (root / "port/callback_test.blood").write_text(checks)
            self.assertIn("passed=3", self.command("blood", "test", cwd=root / "port"))

    def test_concrete_witness_override_and_default_dispatch(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = """
pub trait Value: Copy {
    type Item: Copy;
    fn get(&self) -> i32;
    fn apply<F: FnMut(Self::Item) -> Self::Item>(&mut self, f: F);
    fn mapped<F: FnMut(Self::Item) -> Self::Item>(&self, f: F) -> Self {
        let mut result = *self;
        result.apply(f);
        result
    }
}
impl Value for i32 {
    type Item = i32;
    fn get(&self) -> i32 { *self + 7 }
    fn apply<F: FnMut(i32) -> i32>(&mut self, mut f: F) { *self = f(*self); }
    fn mapped<F: FnMut(i32) -> i32>(&self, mut f: F) -> Self { f(*self) + 100 }
}
impl Value for u8 {
    type Item = u8;
    fn get(&self) -> i32 { *self as i32 + 7 }
    fn apply<F: FnMut(u8) -> u8>(&mut self, mut f: F) { *self = f(*self); }
}
pub fn read<T: Value>(x: T) -> i32 { x.get() }
pub fn overridden(x: i32) -> i32 { x.mapped(|v| v + 5) }
pub fn open_value<T: Value>(x: T) -> T { x.mapped(|v| v) }
"""
            code = self.translate(root, source)
            self.assertIn("impl BaTrait_Value<i32> for i32", code)
            self.assertIn("impl BaTrait_Value<u8> for u8", code)
            self.assertIn("fn mapped__move_Self_Item_____Self_Item", code)
            self.assertIn("i32_mapped(this", code)
            self.assertIn("mapped<u8, u8>(move this", code)
            self.assertNotIn("TODO Value::mapped", code)

            (root / "oracle.rs").write_text(source + """
fn main() {
    println!("{} {}", open_value(4i32), open_value(4u8));
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root).split()
            self.assertEqual(expected, ["104", "4"])
            (root / "port/override_test.blood").write_text("""
namespace baport
test "retained witness override and default dispatch" {
    assert read<i32, i32>(move 4) == 11
    assert overridden(4) == 109
    assert open_value<i32, i32>(move 4) == 104
    assert open_value<u8, u8>(move 4) == 4u8
}
""")
            self.assertIn("passed=1", self.command("blood", "test", cwd=root / "port"))

    def test_unsupported_callbacks_and_open_dispatch(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, SOURCE + """
pub fn open<T: Channels>(x: T) -> T { x.mapped(|v| v) }
pub trait Extra: Copy {
    type Item: Copy;
    fn apply<F: FnMut(Self::Item) -> Self::Item + Clone>(&mut self, f: F);
    fn bounded<F: FnMut(Self::Item) -> Self::Item + Clone>(&self, f: F) -> Self {
        let mut x = *self;
        x.apply(f);
        x
    }
}
pub trait Affine: Copy {
    type Item;
    fn change<F: FnMut(Self::Item) -> Self::Item>(&mut self, f: F);
    fn affine<F: FnMut(Self::Item) -> Self::Item>(&self, f: F) -> Self {
        let mut x = *self;
        x.change(f);
        x
    }
}
""")
            report = json.loads((root / "port/translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            self.assertIsNone(todos["open"])
            self.assertEqual(todos["bounded"], "generic trait operation")
            self.assertEqual(todos["affine"], "generic trait operation")
