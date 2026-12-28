import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MirTextConstants(unittest.TestCase):
    def test_concrete_type_names_and_unresolved_parameters(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "names.rs"
            port = root / "port"
            source.write_text("""
pub struct Ticket;
pub fn label<P>() -> String {
    let name = std::any::type_name::<P>();
    let short = name.strip_prefix("alloc::vec::").unwrap_or(name);
    format!("Frame::<{short}, _>")
}
pub fn inner() -> String { label::<Vec<u32>>() }
pub fn outer() -> String { inner() }
pub fn local_label() -> String { label::<Ticket>() }
pub fn fixed<T>(_: T) -> &'static str { std::any::type_name::<(u8, bool)>() }
pub fn call() -> &'static str { fixed(7u32) }
""")
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            self.assertIsNotNone(functions["label"]["todo"])
            for name in ("inner", "outer", "local_label", "fixed", "call"):
                self.assertIsNone(functions[name]["todo"], name)
            labels = [i for i in report["instances"] if i["rust"] == "label"]
            self.assertEqual(len(labels), 2)
            self.assertTrue(all(i["todo"] is None for i in labels))
            vector = next(i["name"] for i in labels if "Vec" in i["types"][0])
            source.write_text(source.read_text() + """
fn main() {
    println!("{:?}", outer());
    println!("{:?}", local_label());
    println!("{:?}", call());
}
""")
            oracle = root / "oracle"
            # Match the crate identity used by the standalone translation driver.
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--crate-name=ba_input", source, "-o", oracle],
                check=True,
            )
            vec, local_label, fixed = subprocess.check_output([oracle], text=True).splitlines()
            (port / "names_test.blood").write_text(f"""namespace baport
test "indirect MIR string constants" {{
    assert {vector}() == {vec}
    assert inner() == {vec}
    assert outer() == {vec}
    assert local_label() == {local_label}
    assert fixed<u32>(7u32) == {fixed}
    assert call() == {fixed}
}}
""")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, text=True, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result)
