"""Deep differential verification of MapKey::deserialize_bool against pinned serde_json.

Covers valid true/false keys, malformed identifiers, non-boolean string keys,
EOF and unterminated input, cursor line/column positions in errors, exact error
messages, the reader byte offset after the call, and a real caller through
MapAccess::next_key_seed. The generic body is invoked directly with a Copy
witness reader that packs the input bytes into two u64 lanes.
"""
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
JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

INPUTS = [
    b'"true"',
    b'"false"',
    b'"truX"',
    b'"abc"',
    b'"',
    b'',
    b'x',
    b'"FALSE"',
]

CALLER_INPUTS = [
    b'"true":1}',
    b'"false":1}',
    b'"abc":1}',
    b'1}',
]

VARIANT_INPUTS = [b'"true":1', b' \n "false" : 9', b'"abc":', b'"true"', b'"true"x', b'}', b'', b'1']
UNIT_INPUTS = [b'true', b' false!', b'truX', b'']

PROBE = r'''
/// Probe.
pub struct BaBoolVisitor;
impl<'de> serde::de::Visitor<'de> for BaBoolVisitor {
    type Value = bool;
    fn expecting(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
        formatter.write_str("bool witness")
    }
    fn visit_bool<E>(self, value: bool) -> core::result::Result<bool, E> {
        Ok(value)
    }
}

/// Probe.
pub fn ba_probe_keybool(input: &[u8]) -> (u8, u8, u64, u64, u64, alloc::string::String) {
    let mut d = Deserializer::from_slice(input);
    let result = {
        let key = MapKey { de: &mut d };
        serde::Deserializer::deserialize_bool(key, BaBoolVisitor)
    };
    let offset = d.read.byte_offset() as u64;
    match result {
        Ok(v) => (1, v as u8, 0, 0, offset, alloc::string::String::new()),
        Err(e) => (0, 0, e.line() as u64, e.column() as u64, offset, alloc::format!("{}", e)),
    }
}

/// Probe.
pub fn ba_probe_caller(input: &[u8], mode: u8) -> (u8, u8, u64, u64, u64, alloc::string::String) {
    use serde::de::{EnumAccess as _, MapAccess as _};
    struct KeySeed;
    impl<'de> serde::de::DeserializeSeed<'de> for KeySeed {
        type Value = bool;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> core::result::Result<bool, D::Error> {
            serde::Deserializer::deserialize_bool(d, BaBoolVisitor)
        }
    }
    let mut d = Deserializer::from_slice(input);
    let result = match mode {
        b'V' => VariantAccess::new(&mut d).variant_seed(KeySeed).map(|(v, _)| Some(v)),
        b'U' => UnitVariantAccess::new(&mut d).variant_seed(KeySeed).map(|(v, _)| Some(v)),
        _ => MapAccess { de: &mut d, first: true }.next_key_seed(KeySeed),
    };
    let offset = d.read.byte_offset() as u64;
    match result {
        Ok(Some(v)) => (1, v as u8, 0, 0, offset, alloc::string::String::new()),
        Ok(None) => (2, 0, 0, 0, offset, alloc::string::String::new()),
        Err(e) => (0, 0, e.line() as u64, e.column() as u64, offset, alloc::format!("{}", e)),
    }
}

/// Probe.
pub fn ba_probe_run() {
    let inputs: &[&[u8]] = INPUTS_RUST;
    let caller_inputs: &[(u8, &[u8])] = CALLER_INPUTS_RUST;
    for input in inputs {
        let direct = ba_probe_keybool(input);
        std::println!(
            "D{}|{}|{}|{}|{}|{}",
            direct.0, direct.1, direct.2, direct.3, direct.4, direct.5
        );
    }
    for &(mode, input) in caller_inputs {
        let caller = ba_probe_caller(input, mode);
        std::println!(
            "{}{}|{}|{}|{}|{}|{}",
            mode as char, caller.0, caller.1, caller.2, caller.3, caller.4, caller.5
        );
    }
}
'''

WITNESS = r'''
@derive(Copy)
struct CopyBytes { lo: u64, hi: u64, len: u64, index: u64, failed: bool }

fn byte_at(r: CopyBytes, i: u64) -> u8 {
    let v = if i < 8u64 { (r.lo >> (i * 8u64)) & 255u64 } else { (r.hi >> ((i - 8u64) * 8u64)) & 255u64 }
    v.to_u8()
}

fn pos_at(r: CopyBytes, limit: u64) -> Position {
    let pos = Position { line: 1u64, column: 0u64 }
    let i = 0u64
    while i < limit && i < r.len {
        if byte_at(r, i) == 10u8 { pos.line += 1u64; pos.column = 0u64 }
        else { pos.column += 1u64 }
        i += 1u64
    }
    pos
}

impl BaTrait_read_Read for CopyBytes {
    fn should_early_return_if_failed() -> bool { false }
    fn parse_str_raw(mut r: CopyBytes, mut scratch: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> { assert false }
    fn position(r: CopyBytes) -> Position { pos_at(r, r.index) }
    fn peek_position(r: CopyBytes) -> Position { pos_at(r, r.index + 1u64) }
    fn byte_offset(r: CopyBytes) -> u64 { r.index }
    fn discard(mut r: CopyBytes) -> () { r.index += 1u64 }
    fn peek(mut r: CopyBytes) -> std.Result<Option<u8>, Error> {
        if r.index < r.len { .Ok(.Some(byte_at(r, r.index))) } else { .Ok(.None) }
    }
    fn next(mut r: CopyBytes) -> std.Result<Option<u8>, Error> {
        if r.index >= r.len { return .Ok(.None) }
        let ch = byte_at(r, r.index)
        r.index += 1u64
        .Ok(.Some(ch))
    }
    fn ignore_str(mut r: CopyBytes) -> std.Result<(), Error> { assert false }
    fn decode_hex_escape(mut r: CopyBytes) -> std.Result<u16, Error> { assert false }
    fn parse_str(mut r: CopyBytes, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> {
        while r.index < r.len && byte_at(r, r.index) != 34u8 {
            if byte_at(r, r.index) < 32u8 {
                let bad = pos_at(r, r.index)
                return .Err(Error { err: ErrorImpl { code: ErrorCode.ControlCharacterWhileParsingString, line: bad.line, column: bad.column } })
            }
            assert byte_at(r, r.index) != 92u8
            scratch.push(byte_at(r, r.index))
            r.index += 1u64
        }
        assert r.index < r.len
        r.index += 1u64
        match (try std.text.from_utf8_slice(scratch[..])) {
            .Ok(s) => .Ok(Reference<str>.Copied { field0: s.clone() }),
            .Err(_) => { assert false }
        }
    }
    fn set_failed(mut r: CopyBytes, mut failed: bool) { assert false }
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pack(data):
    lo = hi = 0
    for i, byte in enumerate(data[:16]):
        if i < 8:
            lo |= byte << (i * 8)
        else:
            hi |= byte << ((i - 8) * 8)
    return lo, hi, len(data)


def lane(data):
    lo, hi, length = pack(data)
    return f"CopyBytes {{ lo: {lo}u64, hi: {hi}u64, len: {length}u64, index: 0u64, failed: false }}"


def blood_string(text):
    # Literal CR/LF must not become host-dependent source newlines when a
    # fixture is written with Windows text-mode newline conversion.
    escaped = (text.replace("\\", "\\\\").replace('"', '\\"')
               .replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t"))
    return '"' + escaped + '"'


def rust_vec(data):
    out = []
    for byte in data:
        if byte in (34, 92):
            out.append("\\" + chr(byte))
        elif 32 <= byte < 127:
            out.append(chr(byte))
        else:
            out.append("\\x%02x" % byte)
    return 'b"' + "".join(out) + '"'


@unittest.skipUnless(
    (JSON_ROOT / "Cargo.toml").exists() and installed(),
    "requires serde_json, Blood, cargo and the pinned rustc-dev nightly",
)
class JsonMapKeyBool(unittest.TestCase):
    def test_mapkey_deserialize_bool_deep(self):
        inputs = list(INPUTS)
        caller_inputs = list(CALLER_INPUTS)
        groups = {"C": caller_inputs, "V": VARIANT_INPUTS, "U": UNIT_INPUTS}
        for data in inputs + caller_inputs + VARIANT_INPUTS + UNIT_INPUTS:
            self.assertLessEqual(len(data), 16, "inputs must fit the 16 byte witness lanes")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "serde_json"
            shutil.copytree(
                JSON_ROOT,
                source,
                ignore=shutil.ignore_patterns("target", ".git"),
                symlinks=True,
            )
            probe = PROBE.replace(
                "CALLER_INPUTS_RUST",
                "&[" + ", ".join(f"(b'{mode}', {rust_vec(data)})"
                                for mode, cases in groups.items() for data in cases) + "]",
            ).replace(
                "INPUTS_RUST",
                "&[" + ", ".join(rust_vec(data) for data in inputs) + "]",
            )
            de = source / "src/de.rs"
            de.write_text(de.read_text() + probe)
            lib = source / "src/lib.rs"
            lib.write_text(lib.read_text() + "\n#[doc(hidden)] pub use de::ba_probe_run;\n")

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="mapkeyoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nserde_json={path="' + source.as_posix() + '"}\n'
            )
            (oracle_crate / "src/main.rs").write_text(
                "fn main() { serde_json::ba_probe_run(); }\n"
            )
            oracle_output = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=oracle_crate, text=True
            ).splitlines()
            self.assertEqual(len(oracle_output), len(inputs) + sum(map(len, groups.values())))

            def parse(line):
                outcome, value, line_no, column, offset, message = line[1:].split("|", 5)
                return dict(
                    outcome=int(outcome), value=int(value), line=int(line_no),
                    column=int(column), offset=int(offset), message=message,
                )

            direct = [parse(line) for line in oracle_output if line.startswith("D")]
            caller = [parse(line) for line in oracle_output if line.startswith("C")]
            self.assertEqual(len(direct), len(inputs))
            self.assertEqual(len(caller), len(caller_inputs))
            self.assertEqual(direct[0]["outcome"], 1)
            self.assertEqual(direct[0]["value"], 1)
            self.assertEqual(direct[1]["value"], 0)
            self.assertEqual(direct[4]["outcome"], 0)
            self.assertIn("invalid type", direct[3]["message"])

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(functions["de__MapKey__a__R__deserialize_bool"]["todo"])
            self.assertIsNone(functions["de__MapAccess__a__R__next_key_seed"]["todo"])
            generated = (port / "port.blood").read_text()

            trait = "BaTrait_serde_de_Visitor"
            signatures = generated.split(f"pub trait {trait}<Self_Value> {{", 1)[1].split("\n}", 1)[0]
            visitor_impl = ["@derive(Copy)\nstruct BaBoolCopyVisitor {}", f"impl {trait}<bool> for BaBoolCopyVisitor {{"]
            for signature in signatures.strip().splitlines():
                name = signature.split("fn ", 1)[1].split("(", 1)[0]
                body = "assert false"
                if name == "expecting":
                    body = '"bool witness"'
                elif name == "visit_bool_error__Error":
                    body = ".Ok(arg1)"
                visitor_impl.append(signature.replace("Self_Value", "bool") + " { " + body + " }")
            visitor_impl.append("}")
            visitor_impl.append(
                "impl BaShared_serde_de_Error_invalid_type<Error> for BaBoolCopyVisitor {\n"
                "    fn invoke(input: Ext_serde__de__Unexpected, object: Self) -> Error {\n"
                '        let message = "invalid type: ".clone()\n'
                "        message.push(error__JsonUnexpected__a__fmt(JsonUnexpected { field0: move input }))\n"
                '        message.push(", expected ")\n'
                '        message.push("bool witness")\n'
                "        Error { err: ErrorImpl { code: ErrorCode.Message { field0: move message }, line: 0, column: 0 } }\n"
                "    }\n"
                "}"
            )
            seed_rows = generated.split("pub trait BaTrait_serde_de_DeserializeSeed<Self_Value> {", 1)[1].split("\n}", 1)[0]
            seed_impl_lines = [
                "@derive(Copy)\nstruct BaKeySeed {}",
                "impl BaTrait_serde_de_DeserializeSeed<bool> for BaKeySeed {",
            ]
            for row in seed_rows.strip().splitlines():
                seed_impl_lines.append(row.replace("Self_Value", "bool") + " { assert false }")
            seed_impl_lines.append("}")
            variants = {"V": "de__VariantAccess__a__R__variant_seed", "U": "de__UnitVariantAccess__a__R__variant_seed"}
            for mode, method in {"C": "de__MapAccess__a__R__next_key_seed", **variants}.items():
                self.assertIsNone(functions[method]["todo"])
                witness, = re.findall(rf"pub trait (BaLoan_{method}_deserialize(?:_\d+)?)<", generated)
                receiver = "_mut_de__Deserializer_R" if mode == "U" else "de__MapKey__a__R"
                seed_impl_lines.append(
                    f"impl {witness}<Deserializer<CopyBytes>, std.Result<bool, Error>> for BaKeySeed {{\n"
                    "    fn invoke(move visitor: Self, mut input: Deserializer<CopyBytes>) -> std.Result<bool, Error> {\n"
                    f"        match (try {receiver}__deserialize_bool<CopyBytes, bool, BaBoolCopyVisitor>(mut input, move BaBoolCopyVisitor {{}})) {{\n"
                    "            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)\n"
                    "        }\n"
                    "    }\n"
                    "}"
                )
            seed_impl = "\n".join(seed_impl_lines)

            lines = [
                "namespace baport",
                *visitor_impl,
                "",
                WITNESS,
                seed_impl,
                'test "mapkey bool deep" {',
            ]
            for index, data in enumerate(inputs):
                expected = direct[index]
                key = f"d{index}"
                lines.append(f"    let {key} = de__Deserializer_R__new<CopyBytes>(move {lane(data)})")
                call = (
                    f"de__MapKey__a__R__deserialize_bool<CopyBytes, bool, BaBoolCopyVisitor>(mut {key}, move BaBoolCopyVisitor {{}})"
                )
                lines.extend(self.assert_case(f"direct{index}", call, expected))
                lines.append(f"    assert BaTrait_read_Read.byte_offset({key}.read) == {expected['offset']}u64")
            for index, data in enumerate(caller_inputs):
                expected = caller[index]
                key = f"c{index}"
                lines.append(f"    let {key}seed = BaKeySeed {{}}")
                lines.append(f"    let {key}de = de__Deserializer_R__new<CopyBytes>(move {lane(data)})")
                lines.append(f"    let {key}access = MapAccessView {{ de: move {key}de, first: true }}")
                call = (
                    f"de__MapAccess__a__R__next_key_seed<CopyBytes, bool, BaKeySeed>(mut {key}access, move {key}seed)"
                )
                lines.extend(self.assert_caller_case(f"caller{index}", call, expected))
            for mode, method in variants.items():
                expected_rows = [parse(line) for line in oracle_output if line.startswith(mode)]
                self.assertEqual(len(expected_rows), len(groups[mode]))
                self.assertEqual({row["outcome"] for row in expected_rows}, {0, 1})
                for index, (data, expected) in enumerate(zip(groups[mode], expected_rows)):
                    key = f"variant{mode}{index}"
                    lines.append(f"    let {key} = de__Deserializer_R__new<CopyBytes>(move {lane(data)})")
                    call = f"{method}<CopyBytes, bool, BaKeySeed>(mut {key}, move BaKeySeed {{}})"
                    lines.extend(self.assert_case(key, call, expected))
                    lines.append(f"    assert BaTrait_read_Read.byte_offset({key}.read) == {expected['offset']}u64")
            lines.append("}")
            harness = port / "mapkey_test.blood"
            harness.write_text("\n".join(lines) + "\n")

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "port.blood"],
                cwd=port, text=True, capture_output=True,
            )
            diagnostics = json.loads(checked.stdout)
            self.assertEqual(diagnostics["diagnostics"], [], checked.stdout[:2000])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            tested = subprocess.run(
                ["blood", "test", "--json", "port.blood"],
                cwd=port, text=True, capture_output=True, env=env,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout[-3000:] + tested.stderr[-2000:])
            result = json.loads(tested.stdout)
            self.assertEqual(result.get("executed"), 1, tested.stdout[-2000:])

    @staticmethod
    def assert_case(label, call, expected):
        lines = [f"    match (try {call}) {{"]
        if expected["outcome"] == 1:
            want = "true" if expected["value"] else "false"
            lines.append(f"        .Ok(v_{label}) => {{ assert v_{label} == {want} }}")
            lines.append(f"        .Err(e_{label}) => {{ assert false }}")
        else:
            lines.append(f"        .Ok(v_{label}) => {{ assert false }}")
            lines.append(f"        .Err(e_{label}) => {{")
            lines.append(f"            assert error__Error_fmt(e_{label}.value) == {blood_string(expected['message'])}")
            lines.append(f"            assert e_{label}.value.err.line == {expected['line']}u64")
            lines.append(f"            assert e_{label}.value.err.column == {expected['column']}u64")
            lines.append("        }")
        lines.append("    }")
        return lines

    @staticmethod
    def assert_caller_case(label, call, expected):
        lines = [f"    match (try {call}) {{"]
        if expected["outcome"] == 1:
            want = "true" if expected["value"] else "false"
            lines.append(f"        .Ok(o_{label}) => {{ match o_{label} {{ .Some(v_{label}) => {{ assert v_{label} == {want} }}, .None => {{ assert false }} }} }}")
            lines.append(f"        .Err(e_{label}) => {{ assert false }}")
        else:
            lines.append(f"        .Ok(o_{label}) => {{ assert false }}")
            lines.append(f"        .Err(e_{label}) => {{")
            lines.append(f"            assert error__Error_fmt(e_{label}.value) == {blood_string(expected['message'])}")
            lines.append("        }")
        lines.append("    }")
        return lines


if __name__ == "__main__":
    unittest.main()
