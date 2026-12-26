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
pub trait Counter {
    fn read(&self) -> i32;
    fn add(&mut self, n: i32);
    fn score(&self, n: i32) -> i32 { self.read() + n }
    fn update(&mut self, n: i32) -> Result<i32, i32> {
        self.add(n);
        if n < 0 { Err(self.read()) } else { Ok(self.score(n)) }
    }
}
pub struct A(pub i32);
pub struct B(pub i32);
impl Counter for A {
    fn read(&self) -> i32 { self.0 }
    fn add(&mut self, n: i32) { self.0 += n; }
    fn score(&self, n: i32) -> i32 { self.0 - n }
}
impl Counter for B {
    fn read(&self) -> i32 { self.0 + 50 }
    fn add(&mut self, n: i32) { self.0 -= n; }
    fn update(&mut self, n: i32) -> Result<i32, i32> { self.add(n); Ok(self.0) }
}
pub fn invoke(x: &dyn Counter, n: i32) -> i32 { x.score(n) }
pub fn change(x: &mut dyn Counter, n: i32) -> i32 {
    match x.update(n) { Ok(v) => v, Err(v) => v + 100 }
}
pub fn early(x: &mut dyn Counter, n: i32) -> i32 {
    match x.update(if n < 0 { return 5; } else { n }) { Ok(v) => v, Err(v) => v }
}
"""


FLOATS = """
pub trait Convert<T> { fn convert(self) -> T; }
impl Convert<u32> for u32 { fn convert(self) -> u32 { self + 2 } }
impl Convert<u32> for u64 { fn convert(self) -> u32 { self as u32 + 7 } }
pub trait Value: Copy {
    type Raw: Copy;
    fn raw(self) -> Self::Raw;
}
trait Family: Value {
    type Word: Copy;
}
impl Value for f32 {
    type Raw = u32;
    fn raw(self) -> u32 { self.to_bits() }
}
impl Value for f64 {
    type Raw = u64;
    fn raw(self) -> u64 { self.to_bits() }
}
impl Family for f32 { type Word = u32; }
impl Family for f64 { type Word = u32; }

pub struct Output<T> { pub value: T, pub code: u32 }
pub fn classify<T: Family>(x: T, mask: u32) -> Output<T>
where T::Raw: Convert<T::Word>, T::Word: Into<u32> {
    let word: T::Word = x.raw().convert();
    Output { value: x, code: word.into() ^ mask }
}
"""


REPEATED = """
pub trait Convert<S> { fn convert(src: S) -> Self; }
trait Format: Copy {
    type Word: Copy;
    fn word(self) -> Self::Word;
}
impl Format for f32 {
    type Word = i32;
    fn word(self) -> i32 { self as i32 }
}
impl Format for f64 {
    type Word = i64;
    fn word(self) -> i64 { self as i64 }
}
impl Convert<i32> for f32 { fn convert(v: i32) -> Self { v as f32 + 3.0 } }
impl Convert<i64> for f64 { fn convert(v: i64) -> Self { v as f64 - 9.0 } }
impl Convert<i8> for f32 { fn convert(v: i8) -> Self { v as f32 * 2.0 } }
impl Convert<i8> for f64 { fn convert(v: i8) -> Self { v as f64 * 5.0 } }
pub struct Value<T> { pub result: T }
pub fn mix<T>(a: T, b: T, c: T, n: i8) -> Value<T>
where T: Format + Convert<T::Word> + Convert<i8>
       + std::ops::Add<Output = T> + std::ops::Sub<Output = T>
{
    Value { result: T::convert(a.word()) + b - c + T::convert(n) }
}
pub fn caller(x: f64) -> f64 { mix(x, 2.0, 4.0, -1).result }
pub fn word<T: Format>(x: T) -> T::Word { x.word() }
"""


TEXT = """
pub struct Message(pub String);
pub fn make(x: impl Into<String>) -> Message { Message(x.into()) }
pub fn forward<T: Into<String>>(x: T) -> Message { make(x) }
pub fn borrowed(x: &str) -> Message { forward(x) }
pub fn owned(x: String) -> Message { make(x) }
pub fn repeated(x: &str) -> u64 {
    let a = make(x);
    let b = make(x);
    (a.0.len() + b.0.len() + x.len()) as u64
}
pub fn formatted(x: u32) -> Message { make(format!("error {}", x)) }
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class DefaultDispatch(unittest.TestCase):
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

    def test_inherited_and_overridden_methods(self):
        self.check_dispatch(SOURCE, "DynCounter")

    def test_supertrait_dispatch(self):
        source = SOURCE.replace("dyn Counter", "dyn Derived") + """
pub trait Middle: Counter {}
pub trait Derived: Middle {}
impl Middle for B {}
impl Middle for A {}
impl Derived for B {}
impl Derived for A {}
"""
        self.check_dispatch(source, "DynDerived")

    def check_dispatch(self, source, receiver):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, source)
            self.assertIn("impl BaTrait_Counter for A", code)
            self.assertIn("impl BaTrait_Counter for B", code)
            self.assertIn("mutable default dispatch expression", code)
            (root / "oracle.rs").write_text(source + """
fn main() {
    for n in [-5, 0, 13] {
        let mut a = A(8);
        let mut b = B(21);
        println!("{} {} {} {} {} {} {} {}", n, b.score(n), invoke(&a, n), invoke(&b, n),
                 change(&mut a, n), change(&mut b, n), invoke(&a, n), invoke(&b, n));
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = "namespace baport\n"
            for line in expected.splitlines():
                n, direct, a, b, changed_a, changed_b, after_a, after_b = line.split()
                checks += f"""
test "dispatch {n}" {{
    let a = {receiver}.AsA(A {{ field0: 8 }})
    let b = {receiver}.AsB(B {{ field0: 21 }})
    assert score<B>(B {{ field0: 21 }}, {n}) == {direct}
    assert invoke(a, {n}) == {a}
    assert invoke(b, {n}) == {b}
    assert change(mut a, {n}) == {changed_a}
    assert change(mut b, {n}) == {changed_b}
    assert invoke(a, {n}) == {after_a}
    assert invoke(b, {n}) == {after_b}
}}
"""
            (root / "port/dispatch_test.blood").write_text(checks)
            self.assertIn("passed=3", self.command("blood", "test", cwd=root / "port"))

    def test_argument_may_exit_before_writeback(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, SOURCE)
            report = json.loads((root / "port/translation.json").read_text())
            early = next(item for item in report["functions"] if item["name"] == "early")
            self.assertEqual(early["todo"], "mutable default dispatch expression")

    def test_blanket_parent_override_cannot_fall_back_to_default(self):
        with tempfile.TemporaryDirectory() as directory:
            code = self.translate(Path(directory), """
pub trait Parent { fn value(&self) -> u32 { 12 } }
impl<T> Parent for T { fn value(&self) -> u32 { 27 } }
pub trait Child: Parent {}
pub struct Concrete;
impl Child for Concrete {}
pub fn through(x: &dyn Child) -> u32 { x.value() }
""")
            self.assertIn("default trait method", code)
            self.assertNotIn("fn through(", code)

    def test_cast_event_payload(self):
        source = """
pub enum Event { Level(i32) }
pub trait Sink {
    fn set(&mut self, value: i32);
    fn accept(&mut self, event: Event) {
        match event { Event::Level(value) => self.set(value) }
    }
}
pub struct Record(pub i32);
impl Sink for Record { fn set(&mut self, value: i32) { self.0 = value; } }
pub fn notify(sink: &mut dyn Sink, level: f32) {
    sink.accept(Event::Level((level * 100.0) as i32));
}
pub fn skipped(sink: &mut dyn Sink, level: f32) {
    sink.accept(Event::Level((if level < 0.0 { return; } else { level }) as i32));
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, source)
            self.assertNotIn("fn skipped(", code)
            self.assertIn("mutable default dispatch expression", code)
            (root / "oracle.rs").write_text(source + """
fn main() {
    for level in [-0.125, 0.0, 1.75, f32::NAN, f32::INFINITY] {
        let mut record = Record(1);
        notify(&mut record, level);
        println!("{} {}", level.to_bits(), record.0);
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = "namespace baport\n"
            for line in expected.splitlines():
                bits, value = line.split()
                checks += f"""
test "level {bits}" {{
    let sink = DynSink.AsRecord(Record {{ field0: 1 }})
    notify(mut sink, f32.from_bits({bits}u32))
    let actual = match sink {{ .AsRecord(record) => record.field0 }}
    assert actual == {value}
    let direct = Record {{ field0: 0 }}
    accept<Record>(mut direct, move Event.Level {{ field0: {value} }})
    assert direct.field0 == {value}
}}
"""
            (root / "port/event_test.blood").write_text(checks)
            self.assertIn("passed=5", self.command("blood", "test", cwd=root / "port"))

    def test_private_float_dispatch(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, FLOATS)
            self.assertIn("impl BaTrait_Family<u32> for f32", code)
            self.assertIn("impl BaTrait_Family<u32> for f64", code)
            (root / "oracle.rs").write_text(FLOATS + """
fn main() {
    for bits in [0u32, 1, 0x3f800000, 0x80000000, 0x7fc00001] {
        let a = classify(f32::from_bits(bits), 15);
        let b = classify(f64::from_bits(bits as u64), 15);
        println!("{} {} {}", bits, a.code, b.code);
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = "namespace baport\n"
            for line in expected.splitlines():
                bits, a, b = line.split()
                checks += f"""
test "private dispatch {bits}" {{
    let a = classify<u32, u32, f32>(move f32.from_bits({bits}u32), 15u32)
    let b = classify<u32, u64, f64>(move f64.from_bits({bits}u64), 15u32)
    assert a.code == {a}u32 && a.value.to_bits() == {bits}u32
    assert b.code == {b}u32 && b.value.to_bits() == {bits}u64
}}
"""
            (root / "port/float_test.blood").write_text(checks)
            self.assertIn("passed=5", self.command("blood", "test", cwd=root / "port"))

    def test_open_or_incomplete_float_dispatch(self):
        for source in (
            FLOATS.replace("trait Family", "pub trait Family"),
            FLOATS.replace("where T::Raw", "where T: Extra, T::Raw")
            + "pub trait Extra {} impl Extra for f32 {}",
            FLOATS.replace("self as u32 + 7", "std::process::id()"),
        ):
            with self.subTest(source=source), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                code = self.translate(root, source)
                self.assertNotIn("fn classify<", code)
                self.assertNotIn("baDispatch_classify", code)

    def test_repeated_bound_dispatch(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, REPEATED)
            self.assertIn("mix__f64(x,", code)
            self.assertIn("fn mix__f32(", code)
            self.assertIn("fn mix<", code)
            (root / "oracle.rs").write_text(REPEATED + """
fn main() {
    for x in [-7.75f64, -0.0, 3.5, 16777217.0] {
        let a = mix::<f32>(x as f32, 1.25, 5.5, -7).result;
        let b = mix::<f64>(x, 1.25, 5.5, -7).result;
        println!("{} {} {} {} {}", x, a.to_bits(), b.to_bits(), caller(x).to_bits(), word(x));
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            checks = "namespace baport\n"
            for line in self.command(root / "oracle", cwd=root).splitlines():
                value, a, b, concrete, word = line.split()
                x = value if "." in value else value + ".0"
                checks += f"""
test "repeated bounds {x}" {{
    let a = mix<i32, f32>(move {x}f32, move 1.25f32, move 5.5f32, -7)
    let b = mix<i64, f64>(move {x}f64, move 1.25f64, move 5.5f64, -7)
    assert a.result.to_bits() == {a}u32
    assert b.result.to_bits() == {b}u64
    assert caller({x}f64).to_bits() == {concrete}u64
    assert word<i64, f64>(move {x}f64) == {word}i64
}}
"""
            (root / "port/repeated_test.blood").write_text(checks)
            self.assertIn("passed=4", self.command("blood", "test", cwd=root / "port"))

    def test_repeated_bound_needs_all_private_instances(self):
        cases = {
            "open": REPEATED.replace("trait Format", "pub trait Format"),
            "non-float": REPEATED + """
impl Format for i32 {
    type Word = i32;
    fn word(self) -> i32 { self }
}
impl Convert<i32> for i32 { fn convert(v: i32) -> Self { v } }
impl Convert<i8> for i32 { fn convert(v: i8) -> Self { v as i32 } }
""",
            "missing conversion": REPEATED.replace("impl Convert<i8> for f32", "// omitted"),
            "blocked conversion": REPEATED.replace("v as f32 * 2.0", "std::thread::yield_now(); v as f32"),
        }
        for case, source in cases.items():
            with self.subTest(case=case), tempfile.TemporaryDirectory() as directory:
                code = self.translate(Path(directory), source)
                self.assertNotIn("baDispatch_mix", code)
                self.assertNotIn("fn mix<", code)
                self.assertIn("fn mix__f64(", code)
                self.assertIn("fn caller(", code)
                self.assertIn("impl BaTrait_Format<i64> for f64", code)
                self.assertIn("impl BaTrait_Format<i32> for f32", code)

    def test_string_witness(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, TEXT)
            self.assertEqual(code.count("impl BaTrait_std_convert_Into<str> for str"), 1)
            (root / "oracle.rs").write_text(TEXT + """
fn main() {
    for text in ["", "error", "Città 中"] {
        println!("{}", make(text).0);
        println!("{}", borrowed(text).0);
        println!("{}", owned(text.to_owned()).0);
        println!("{}", repeated(text));
        println!("{}", formatted(repeated(text) as u32).0);
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root).splitlines()
            checks = "namespace baport\n"
            for i, text in enumerate(["", "error", "Città 中"]):
                direct, borrowed, owned, length, formatted = expected[5*i:5*i+5]
                checks += f"""
test "text {i}" {{
    assert make<str>(move "{text}".clone()).field0 == "{direct}"
    assert forward<str>(move "{text}".clone()).field0 == "{borrowed}"
    assert borrowed("{text}").field0 == "{borrowed}"
    assert owned(move "{text}".clone()).field0 == "{owned}"
    assert repeated("{text}") == {length}u64
    assert formatted({length}u32).field0 == "{formatted}"
}}
"""
            (root / "port/text_test.blood").write_text(checks)
            self.assertIn("passed=3", self.command("blood", "test", cwd=root / "port"))

    def test_distinct_into_targets(self):
        source = """
pub struct Target(pub u32);
impl From<&str> for Target {
    fn from(x: &str) -> Self { Self(x.len() as u32) }
}
pub fn other<T: Into<Target>>(x: T) -> Target { x.into() }
pub fn alternative(x: &str) -> Target { other(x) }
pub fn dual<T: Into<String> + Into<Target>>(x: T) -> Target { x.into() }
pub fn both(x: &str) -> Target { dual(x) }
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, source)
            self.assertNotIn("impl BaTrait_std_convert_Into<str> for str", code)
            report = json.loads((root / "port/translation.json").read_text())
            reasons = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("alternative", "both"):
                self.assertEqual(reasons[name], "standard trait witness")
