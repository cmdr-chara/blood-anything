import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_json_compound import BLOOD_SINK, JSON_ROOT, ROOT, RUST_SINK


def translate(root):
    port = root / "port"
    subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                    "translate", "--rustc", root / "Cargo.toml", port],
                   check=True, stdout=subprocess.DEVNULL)
    return port


def native(test, root, port, source):
    (port / "digits.blood").write_text(source)
    result = subprocess.run(["blood", "--db", str(root / "db"), "test", "--engine", "native", "digits.blood"],
                            cwd=port, capture_output=True, text=True,
                            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
    report = result.stdout + result.stderr
    test.assertEqual(result.returncode, 0, report)
    count = source.count('\ntest "')
    test.assertIn(f"executed={count} passed={count} ", report)


PROBE = """
use digits::Buffer as Scratch;
pub trait Decimal {
    fn render(&self, x: i64) -> String {
        Scratch::new().format(x).to_owned()
    }
}
pub struct Normal;
pub struct Override;
impl Decimal for Normal {}
impl Decimal for Override {
    fn render(&self, _x: i64) -> String { String::from("override") }
}
pub fn call<T: Decimal>(f: &T, v: i64) -> String { f.render(v) }
pub fn special(v: i64) -> String { Normal.render(v) }
pub fn altered(v: i64) -> String { Override.render(v) }
pub fn effect(n: &mut i64) -> String {
    Scratch::new().format({ *n += 1; *n }).to_owned()
}
pub fn twice(x: i64, y: i64) -> (String, String) {
    let mut buffer = Scratch::new();
    (buffer.format(x).to_owned(), buffer.format(y).to_owned())
}
pub fn replace(x: i64) -> String {
    let mut buffer = Scratch::new();
    let _first = buffer.format(x).to_owned();
    buffer = Scratch::new();
    buffer.format(x).to_owned()
}
pub mod local {
    use super::Scratch;
    trait Local { fn format(self, x: i64) -> &'static str; }
    impl Local for Scratch { fn format(self, _: i64) -> &'static str { "local" } }
    pub fn shadow(v: i64) -> String { Scratch::new().format(v).to_owned() }
}
#[test]
fn check() {
    assert_eq!(call(&Normal, -9), "-9");
    assert_eq!(call(&Override, -9), "override");
    assert_eq!(special(-9), "-9");
    assert_eq!(altered(-9), "override");
    assert_eq!(twice(-9, 12), ("-9".into(), "12".into()));
    assert_eq!(local::shadow(2), "local");
    let mut n = 12;
    assert_eq!(effect(&mut n), "13");
    assert_eq!(n, 13);
}
"""

ORACLE = RUST_SINK + r"""
use serde::ser::SerializeMap;
use std::collections::BTreeMap;

fn check<T: serde::Serialize + Ord + Copy>(ty: &str, value: T) {
    let json = serde_json::to_value(BTreeMap::from([(value, true)])).unwrap();
    let owned = json.as_object().unwrap().keys().next().unwrap();
    for key in [false, true] {
        for fail_at in 0..=if key { 3 } else { 1 } {
            // Ignore the successful opening brace preceding a map key.
            let offset = usize::from(key);
            let mut sink = Sink { fail_at: fail_at + offset, ..Default::default() };
            if fail_at == 0 { sink.fail_at = 0; }
            let mut s = serde_json::Serializer::new(&mut sink);
            let result = if key {
                s.serialize_map(None).unwrap().serialize_key(&value)
            } else {
                value.serialize(&mut s)
            };
            if let Err(e) = &result {
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
            }
            println!("{} {} {} {} {} {} {:?}", ty, owned, key, fail_at,
                     result.is_err(), sink.calls - offset, &sink.bytes[offset..]);
        }
    }
}
fn main() {
"""


def inputs():
    for bits in (8, 16, 32, 64, 128):
        for signed in (True, False):
            ty = ("i" if signed else "u") + str(bits)
            yield ty, 0
            yield ty, (1 << (bits - signed)) - 1
            if signed:
                yield ty, -(1 << (bits - 1))
    yield "i128", -(10**36 + 7)
    yield "u128", 1 << 64
    yield "u128", (1 << 96) + 123


def generate(rows):
    yield BLOOD_SINK
    for i, row in enumerate(rows):
        ty, decimal, key, fail_at, failed, calls, data = row.split(" ", 6)
        n = int(decimal)
        if ty.endswith("128"):
            arg = f"({n % 2**64}u64, {(n >> 64) % 2**64}u64)"
        else:
            arg = decimal + ty
        name = "ser__MapKeySerializer__a__W__F__" if key == "true" else "__a_mut_ser__Serializer_W__F__"
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        if key == "false" and fail_at == "0":
            yield f"""
test "formatter and owned key {ty} case {i}" {{
    let sink = Sink {{ bytes: [], calls: 0, fail_at: 0 }}
    let fmt = CompactFormatter {{}}
    assert (try write_{ty}<CompactFormatter, Sink>(mut fmt, mut sink, {arg})).ok().is_some()
    assert sink.calls == 1
    let expected: Vec<u8> = [{expected}]
    assert sink.bytes == expected
    let k = MapKeySerializer_2 {{}}
    let text = (try value__ser__MapKeySerializer_serialize_{ty}(move k, {arg})).ok() ?? ""
    assert text == "{decimal}"
}}
"""
        yield f"""
test "writer {ty} case {i}" {{
    let s = Serializer<Sink, CompactFormatter> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }},
        formatter: CompactFormatter {{}}
    }}
    let failed = match (try {name}serialize_{ty}<Sink, CompactFormatter>(mut s, {arg})) {{
        .Ok(_) => false, .Err(e) => {{ assert checkError(e.value); true }}
    }}
    assert failed == {failed}
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class Decimal(unittest.TestCase):
    def test_alias_and_overrides(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndigits={package="itoa",version="=1.0.19"}\n'
            )
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(PROBE)
            subprocess.run(["cargo", "test", "--quiet"], cwd=root, check=True)
            port = translate(root)
            src = (port / "port.blood").read_text()
            self.assertIn("// TODO replace at", src)
            self.assertIn("// TODO local::shadow at", src)
            native(self, root, port, """namespace baport

test "verified alias and local dispatch" {
    let f = Normal {}
    let g = Override {}
    assert render<Normal>(f, -9i64) == "-9"
    assert render__Normal(f, -9i64) == "-9"
    assert Override_render(g, -9i64) == "override"
    assert call<Normal>(f, -9i64) == "-9"
    assert call<Override>(g, -9i64) == "override"
    assert special(-9i64) == "-9"
    assert altered(-9i64) == "override"
    let pair = twice(-9i64, 12i64)
    assert pair.0 == "-9" && pair.1 == "12"
    let n: i64 = 12
    assert effect(mut n) == "13"
    assert n == 13
}
""")

    def test_patched_release(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            dep = root / "itoa-1.0.19"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="itoa"\nversion="1.0.19"\nedition="2021"\n')
            (dep / "src/lib.rs").write_text("""
pub struct Buffer;
impl Buffer {
    pub fn new() -> Self { Buffer }
    pub fn format<T>(&mut self, _: T) -> &str { "patched" }
}
""")
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nitoa="=1.0.19"\n[patch.crates-io]\nitoa={path="itoa-1.0.19"}\n'
            )
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("""
pub fn fake(x: u32) -> String { itoa::Buffer::new().format(x).to_owned() }
""")
            text = (translate(root) / "port.blood").read_text()
            self.assertIn("// TODO fake at", text)
            self.assertNotIn("push_u64", text)

    @unittest.skipUnless((JSON_ROOT / "Cargo.toml").exists(), "requires serde_json")
    def test_json(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="digits-check"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nserde="1"\nserde_json={path="' + JSON_ROOT.as_posix() + '"}\n'
            )
            (root / "src").mkdir()
            cases = "".join(f'    check("{ty}", {n}{ty});\n' for ty, n in inputs())
            (root / "src/main.rs").write_text(ORACLE + cases + "}\n")
            rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            port = root / "port"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", JSON_ROOT / "Cargo.toml", port],
                           check=True, stdout=subprocess.DEVNULL)
            native(self, root, port, "".join(generate(rows.splitlines())))


if __name__ == "__main__":
    unittest.main()
