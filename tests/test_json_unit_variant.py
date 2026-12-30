"""Differential verification of VariantAccess::unit_variant on pinned serde_json."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_json_mapkey_bool import (
    CLI, JSON_ROOT, TOOLCHAIN, WITNESS, blood_string, installed, lane, rust_vec,
)

INPUTS = [
    b"null",
    b" nullx",
    b"nulX",
    b"nu",
    b"true",
    b"",
    b" \nnull",
    b"nXll",
]

PROBE = r'''
/// Probe unit_variant.
pub fn ba_probe_unit_variant(input: &[u8]) -> (u8, u64, u64, u64, alloc::string::String) {
    use serde::de::VariantAccess as _;
    let mut d = Deserializer::from_slice(input);
    let result = {
        let access = VariantAccess::new(&mut d);
        access.unit_variant()
    };
    let offset = d.read.byte_offset() as u64;
    match result {
        Ok(()) => (1, 0, 0, offset, alloc::string::String::new()),
        Err(e) => (0, e.line() as u64, e.column() as u64, offset, alloc::format!("{}", e)),
    }
}

/// Probe unit_variant.
pub fn ba_probe_unit_variants() {
    let inputs: &[&[u8]] = &[INPUTS_RUST];
    for input in inputs {
        let row = ba_probe_unit_variant(input);
        std::println!("{}|{}|{}|{}|{}", row.0, row.1, row.2, row.3, row.4);
    }
}
'''


def oracle(root):
    source = root / "json"
    shutil.copytree(JSON_ROOT, source, ignore=shutil.ignore_patterns("target", ".git"))
    probe = PROBE.replace("INPUTS_RUST", ", ".join(map(rust_vec, INPUTS)))
    with (source / "src/de.rs").open("a") as stream:
        stream.write(probe)
    with (source / "src/lib.rs").open("a") as stream:
        stream.write("\n#[doc(hidden)] pub use de::ba_probe_unit_variants;\n")
    (root / "Cargo.toml").write_text(
        '[package]\nname="unit_variant_probe"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nserde_json={path="json"}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { serde_json::ba_probe_unit_variants(); }")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
    ).splitlines()


def cases(rows):
    for i, data in enumerate(INPUTS):
        status, line, column, offset, message = next(rows).split("|", 4)
        yield f'''
test "unit_variant {i}" {{
    let de = de__Deserializer_R__new<CopyBytes>(move {lane(data)})
    let result = try de__VariantAccess__a__R__unit_variant<CopyBytes>(mut de)
    assert de.read.index == {offset}u64 && de.remaining_depth == 128u8
'''
        if status == "1":
            yield '    match result { .Ok(_) => (), .Err(_) => { assert false } }\n'
        else:
            yield '    match result { .Ok(_) => { assert false }, .Err(e) => {\n'
            yield f'        assert error__Error_fmt(e.value) == {blood_string(message)}\n'
            yield '    } }\n'
        yield '}'


@unittest.skipUnless(installed() and JSON_ROOT.exists(), "requires pinned JSON, rustc and Blood")
class JsonUnitVariant(unittest.TestCase):
    def test_unit_variant_direct_generic_reader(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual(len(rows), len(INPUTS))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            harness = ["namespace baport", WITNESS, *cases(iter(rows))]
            (port / "unit_variant_test.blood").write_text("\n".join(harness))
            tested = subprocess.run(
                ["blood", "test", "--db", root / "native.db", "--engine", "native", "--json"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout[-1600:] + tested.stderr[:1200])
            result = json.loads(tested.stdout)
            self.assertEqual(result["executed"], len(INPUTS))
            self.assertEqual(result["passed"], len(INPUTS))
