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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
#[derive(Default)]
pub enum E {
    #[default]
    A,
    B(u8),
}

pub struct NoDefault;

#[derive(Default)]
pub enum GE<T> {
    #[default]
    A,
    B(T),
}

#[derive(Default)]
pub struct Inner {
    pub a: u8,
    pub e: E,
    pub opt: Option<u8>,
    pub pair: (u8, bool),
    pub arr: [u16; 3],
    pub text: String,
    pub vals: Vec<u8>,
}

pub enum Manual { A, B(u8) }
impl Default for Manual {
    fn default() -> Self { Manual::B(9) }
}

pub fn e_default() -> E { E::default() }
pub fn generic_default<T>() -> GE<T> { GE::default() }
pub fn generic_u8() -> GE<u8> { generic_default() }
pub fn generic_nodefault() -> GE<NoDefault> { generic_default() }
pub fn inner_default() -> Inner { Inner::default() }
pub fn manual_default() -> Manual { Manual::default() }
pub fn take_local() -> u64 {
    let mut slot = E::B(9);
    let old = std::mem::take(&mut slot);
    let old_value = match old { E::A => 1, E::B(x) => x as u64 + 10 };
    let new_value = match slot { E::A => 100, E::B(x) => x as u64 };
    old_value + new_value
}
pub fn unwrap_e(x: Option<E>) -> E { x.unwrap_or_default() }
'''

ORACLE = r'''
fn main() {
    println!("e {}", match e_default() { E::A => 1, E::B(x) => x as u64 + 10 });
    println!("directu {}", match generic_default::<u8>() { GE::A => 1, GE::B(_) => 0 });
    println!("u {}", match generic_u8() { GE::A => 1, GE::B(_) => 0 });
    println!("no {}", match generic_nodefault() { GE::A => 1, GE::B(_) => 0 });
    let inner = inner_default();
    println!("inner {} {} {} {} {} {} {} {}",
        inner.a,
        match inner.e { E::A => 1, E::B(x) => x as u64 + 10 },
        inner.opt.unwrap_or(77),
        inner.pair.0,
        inner.pair.1 as u8,
        inner.arr.iter().map(|x| *x as u64).sum::<u64>(),
        inner.text.len(),
        inner.vals.len());
    println!("manual {}", match manual_default() { Manual::A => 1, Manual::B(x) => x as u64 + 10 });
    println!("take {}", take_local());
    println!("unwrapsome {}", match unwrap_e(Some(E::B(4))) { E::A => 1, E::B(x) => x as u64 + 10 });
    println!("unwrapnone {}", match unwrap_e(None) { E::A => 1, E::B(x) => x as u64 + 10 });
}
'''

NEGATIVE = r'''
pub enum Fake { A, B(u8) }
#[automatically_derived]
impl Default for Fake {
    fn default() -> Self { Fake::B(77) }
}
pub fn fake_default() -> Fake { Fake::default() }
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class EnumDerivedDefault(unittest.TestCase):
    def translate(self, root, name, text):
        source = root / name
        source.write_text(text)
        port = root / (name + "-port")
        result = subprocess.run(
            [sys.executable, SKILL / "scripts/ba.py", "translate", source, port, "--rustc"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_enum_defaults_match_rust_and_stay_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            rows = dict(line.split(maxsplit=1) for line in subprocess.check_output([binary], text=True).splitlines())
            self.assertEqual(rows, {
                "e": "1", "directu": "1", "u": "1", "no": "1",
                "inner": "0 1 77 0 0 0 0 0", "manual": "19", "take": "119",
                "unwrapsome": "14", "unwrapnone": "1",
            })

            port, report = self.translate(root, "enum_defaults.rs", SOURCE)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "e_default", "generic_default", "generic_u8", "generic_nodefault",
                "inner_default", "manual_default", "take_local", "unwrap_e",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            checks = ["namespace baport", "", 'test "derived enum defaults match Rust" {']
            checks.append("    assert match e_default() { .A => true, _ => false }")
            # Invoke the generic body directly as well as through its Rust callers.
            checks.append("    assert match generic_default<u8>() { .A => true, _ => false }")
            checks.append("    assert match generic_default<NoDefault>() { .A => true, _ => false }")
            checks.append("    assert match generic_default__u8() { .A => true, _ => false }")
            checks.append("    assert match generic_default__NoDefault() { .A => true, _ => false }")
            checks.append("    assert match generic_u8() { .A => true, _ => false }")
            checks.append("    assert match generic_nodefault() { .A => true, _ => false }")
            inner = rows["inner"].split()
            checks.append("    let inner = inner_default()")
            checks.append(f"    assert inner.a == {inner[0]}u8")
            checks.append("    assert match inner.e { .A => true, _ => false }")
            checks.append(f"    assert inner.opt.unwrap_or(77u8) == {inner[2]}u8")
            checks.append(f"    assert inner.pair.0 == {inner[3]}u8")
            checks.append("    assert inner.pair.1 == " + ("true" if inner[4] == "1" else "false"))
            checks.append(f"    assert inner.arr[0] + inner.arr[1] + inner.arr[2] == {inner[5]}u16")
            checks.append(f"    assert inner.text.len() == {inner[6]}u64")
            checks.append(f"    assert inner.vals.len() == {inner[7]}u64")
            checks.append(f"    assert match manual_default() {{ .B {{ field0: value }} => value + 10u8 == {rows['manual']}u8, _ => false }}")
            checks.append(f"    assert take_local() == {rows['take']}u64")
            checks.append(f"    assert match unwrap_e(.Some(E.B {{ field0: 4u8 }})) {{ .B {{ field0: value }} => value + 10u8 == {rows['unwrapsome']}u8, _ => false }}")
            checks.append("    assert match unwrap_e(.None) { .A => true, _ => false }")
            checks.append("}")
            test = port / "enum_defaults_test.blood"
            test.write_text("\n".join(checks) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "enum_defaults_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            negative, report = self.translate(root, "fake_default.rs", NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["fake_default"]["todo"])
            self.assertNotIn("Fake.A", (negative / "port.blood").read_text())


if __name__ == "__main__":
    unittest.main()
