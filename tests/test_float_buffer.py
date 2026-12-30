import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

from test_itoa_buffer import native, translate
from test_json_compound import BLOOD_SINK, JSON_ROOT, ROOT, RUST_SINK


RUST = RUST_SINK + r"""
use serde::ser::SerializeMap;
use serde_json::ser::{CompactFormatter, Formatter};

fn check<T: serde::Serialize + Copy>(width: u32, bits: u64, value: T, raw: &str) {
    let mut object = serde_json::value::Serializer.serialize_map(None).unwrap();
    let key = object.serialize_key(&value);
    if key.is_ok() {
        object.serialize_value(&true).unwrap();
        assert_eq!(object.end().unwrap()[raw], true);
    } else {
        assert!(key.unwrap_err().to_string().contains("finite"));
    }
    for key in [false, true] {
        for fail_at in 0..=if key { 3 } else { 1 } {
            let offset = usize::from(key);
            let mut sink = Sink { ..Default::default() };
            if fail_at > 0 { sink.fail_at = fail_at + offset; }
            let mut ser = serde_json::Serializer::new(&mut sink);
            let result = if key {
                ser.serialize_map(None).unwrap().serialize_key(&value)
            } else {
                value.serialize(&mut ser)
            };
            let outcome = match result {
                Ok(()) => "ok",
                Err(e) if e.io_error_kind() == Some(io::ErrorKind::BrokenPipe) => "io",
                Err(e) if key && e.to_string().contains("finite") => "invalid",
                Err(e) => panic!("{}", e),
            };
            println!("{width} {bits} {raw} {key} {fail_at} {outcome} {} {:?}",
                     sink.calls - offset, &sink.bytes[offset..]);
        }
    }
}

fn main() {
"""


def bits(width):
    spec = ">f" if width == 32 else ">d"
    fraction = 23 if width == 32 else 52
    infinity = ((1 << (width - fraction - 1)) - 1) << fraction
    yield from [1, 2, (1 << fraction) - 1, 1 << fraction, (1 << fraction) + 1,
                infinity - 1, infinity, infinity | (1 << (width - 1)), infinity + 1,
                (1 << width) - 1]
    for value in [0.0, -0.0, 1.0, -1.25, 1e-7, 1e-6, 1e-5, 1e12, 1e13, 1e15,
                  1e16, 1.2345678901234567, 123456.25, -5.0507837461e-27]:
        yield int.from_bytes(struct.pack(spec, value), "big")


def oracle(width):
    samples = list(bits(width))
    if width == 64:
        number = """
        if let Some(n) = serde_json::Number::from_f64(x) {
            assert_eq!(n.to_string(), raw);
            assert_eq!(format!("{n:?}"), format!("Number({raw})"));
        }
"""
    else:
        number = ""
    fraction = 23 if width == 32 else 52
    return f"""
    let inputs: [u{width}; {len(samples)}] = {samples};
    for b in inputs {{
        let x = f{width}::from_bits(b);
        let mut bytes = Vec::new();
        CompactFormatter.write_f{width}(&mut bytes, x).unwrap();
        let raw = String::from_utf8(bytes).unwrap();
        {number}
        check({width}, b as u64, x, &raw);
    }}
    // Exercise every exponent, the asymmetric rounding interval,
    // both boundaries of each binade, and a nontrivial significand.
    for exponent in 0..{1 << (width - fraction - 1)}u{width} {{
        let mut bytes = Vec::new();
        for mantissa in [0, 1, {(1 << fraction) - 1}, {((1 << fraction) * 3 // 7)}] {{
            let x = f{width}::from_bits((exponent << {fraction}) | mantissa);
            CompactFormatter.write_f{width}(&mut bytes, x).unwrap();
            bytes.push(b',');
        }}
        println!("binade {width} {{exponent}} {{}}", String::from_utf8(bytes).unwrap());
    }}
"""


def generate(rows):
    yield BLOOD_SINK
    # Verify every 128-bit multiplier against exact integer arithmetic.
    for start in range(-293, 325, 24):
        yield f'\ntest "normalized powers from {start}" {{\n'
        for power in range(start, min(start + 24, 325)):
            numerator = 10 ** max(power, 0)
            denominator = 10 ** max(-power, 0)
            shift = 128 - numerator.bit_length() + denominator.bit_length()
            significand = (numerator << max(0, shift)) // (denominator << max(0, -shift))
            if significand >= 2**128:
                significand >>= 1
            assert 2**127 <= significand < 2**128
            high, low = divmod(significand, 2**64)
            yield f'    assert baDecimalPower({power}i64) == ({high}u64, {low}u64)\n'
        yield '}\n'
    binades = {32: [], 64: []}
    for row in rows:
        if row.startswith("binade "):
            _, width, exponent, expected = row.split()
            assert int(exponent) == len(binades[int(width)])
            binades[int(width)].append(expected)
            continue
        width, source, raw, key, at, outcome, calls, data = row.split(" ", 7)
        ty = "f" + width
        arg = f"{ty}.from_bits({source}u{width})"
        method = "ser__MapKeySerializer__a__W__F__" if key == "true" else "__a_mut_ser__Serializer_W__F__"
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        if key == "true" and at == "0":
            value = "true" if outcome == "invalid" else "false"
            number = ""
            if width == "64" and outcome == "ok":
                number = f"""
    let n = Number {{ n: N.Float {{ field0: {arg} }} }}
    assert number__Number_fmt(n) == "{raw}"
    assert number__Number_fmt_debug(n) == "Number({raw})"
"""
            yield f"""
test "float formatter and owned key {ty} {source}" {{
    let sink = Sink {{ bytes: [], calls: 0, fail_at: 0 }}
    let fmt = CompactFormatter {{}}
    assert (try write_{ty}<CompactFormatter, Sink>(mut fmt, mut sink, {arg})).ok().is_some()
    let bytes: [u8] = "{raw}"
    assert sink.calls == 1 && sink.bytes == bytes.to_vec()
    let k = MapKeySerializer_2 {{}}
    let owned = try value__ser__MapKeySerializer_serialize_{ty}(move k, {arg})
    assert match owned {{
        .Ok(v) => !{value} && v == "{raw}",
        .Err(e) => {value} && match e.value.err.code {{ .FloatKeyMustBeFinite => true, _ => false }}
    }}
    {number}
}}
"""
        yield f"""
test "float writer {ty} bits {source} key {key} fail {at}" {{
    let s = Serializer<Sink, CompactFormatter> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {at} }},
        formatter: CompactFormatter {{}}
    }}
    let result = try {method}serialize_{ty}<Sink, CompactFormatter>(mut s, {arg})
    assert match result {{
        .Ok(_) => "{outcome}" == "ok",
        .Err(e) => match e.value.err.code {{
            .FloatKeyMustBeFinite => "{outcome}" == "invalid",
            _ => "{outcome}" == "io" && checkError(e.value)
        }}
    }}
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""
    for width, values in binades.items():
        fraction = 23 if width == 32 else 52
        for start in range(0, len(values), 64):
            expected = "".join(values[start:start + 64])
            yield f"""
test "exponents f{width} from {start}" {{
    let actual = "".clone()
    let exp = {start}u64
    let mantissas: Vec<u64> = [0, 1, {(1 << fraction) - 1}, {(1 << fraction) * 3 // 7}]
    while exp < {start + 64} {{
        for tail in mantissas {{
            actual.push(baFloatDecimal((exp << {fraction}) | tail, {str(width == 32).lower()}))
            actual.push(",")
        }}
        exp += 1
    }}
    assert actual == "{expected}"
}}
"""


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class FloatBuffer(unittest.TestCase):
    def test_verified_alias(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="floating"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndigits={package="zmij",version="=1.0.23"}\n'
            )
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(r"""
use digits::Buffer as Scratch;
pub trait Decimal {
    fn render(&self, value: f32) -> String {
        Scratch::new().format_finite(value).to_owned()
    }
}
pub struct Normal;
pub struct Override;
impl Decimal for Normal {}
impl Decimal for Override {
    fn render(&self, _: f32) -> String { String::from("override") }
}
pub fn call<T: Decimal>(fmt: &T, n: f32) -> String { fmt.render(n) }
pub fn special(n: f32) -> String { Normal.render(n) }
pub fn altered(n: f32) -> String { Override.render(n) }
pub fn replace(x: f32) -> String {
    let mut b = Scratch::new();
    let _ = b.format_finite(x).to_owned();
    b = Scratch::new();
    b.format_finite(x).to_owned()
}
pub mod local {
    use super::Scratch;
    trait Local { fn format_finite(self, x: f32) -> &'static str; }
    impl Local for Scratch { fn format_finite(self, _: f32) -> &'static str { "local" } }
    pub fn shadow(v: f32) -> String { Scratch::new().format_finite(v).to_owned() }
}
#[test]
fn check() {
    assert_eq!(call(&Normal, -0.0), "-0.0");
    assert_eq!(call(&Override, -0.0), "override");
    assert_eq!(special(-0.0), "-0.0");
    assert_eq!(altered(-0.0), "override");
    assert_eq!(local::shadow(-0.0), "local");
}
""")
            subprocess.run(["cargo", "test", "--quiet"], cwd=root, check=True)
            port = translate(root)
            text = (port / "port.blood").read_text()
            self.assertIn("// TODO replace at", text)
            self.assertIn("// TODO local::shadow at", text)
            native(self, root, port, """namespace baport

test "float default specialization and local override" {
    let n = Normal {}
    let o = Override {}
    let value = f32.from_bits(2147483648u32)
    assert render<Normal>(n, value) == "-0.0"
    assert render__Normal(n, value) == "-0.0"
    assert Override_render(o, value) == "override"
    assert call<Normal>(n, value) == "-0.0"
    assert call<Override>(o, value) == "override"
    assert special(value) == "-0.0"
    assert altered(value) == "override"
}
""")
            dep = root / "zmij-1.0.23"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="zmij"\nversion="1.0.23"\nedition="2021"\n')
            (dep / "src/lib.rs").write_text("""
pub struct Buffer;
impl Buffer {
    pub fn new() -> Self { Buffer }
    pub fn format_finite(&mut self, _: f32) -> &str { "patched" }
}
""")
            with (root / "Cargo.toml").open("a") as manifest:
                manifest.write('[patch.crates-io]\nzmij={path="zmij-1.0.23"}\n')
            patched = root / "patched"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", root / "Cargo.toml", patched],
                           check=True, stdout=subprocess.DEVNULL)
            text = (patched / "port.blood").read_text()
            self.assertIn("// TODO Decimal::render at", text)
            self.assertNotIn("baFloatDecimal", text)

    @unittest.skipUnless((JSON_ROOT / "Cargo.toml").exists(), "requires serde_json")
    def test_json(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="float-check"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nserde="1"\nserde_json={path="' + JSON_ROOT.as_posix() + '"}\n'
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(RUST + oracle(32) + oracle(64) + "}\n")
            rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            port = root / "port"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", JSON_ROOT / "Cargo.toml", port],
                           check=True, stdout=subprocess.DEVNULL)
            native(self, root, port, "".join(generate(rows.splitlines())))


if __name__ == "__main__":
    unittest.main()
