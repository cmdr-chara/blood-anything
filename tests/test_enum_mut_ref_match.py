import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub enum Payload { First(Vec<u8>), Second(Vec<u8>) }
fn helper(x: &mut Vec<u8>) { x[0] = x[0].wrapping_add(7); x.push(44); }
pub fn edit(e: &mut Payload) {
    match *e {
        Payload::First(ref mut p) => {
            p[0] = p[0].wrapping_add(3);
            p.push(33);
        }
        Payload::Second(ref mut p) => helper(p),
    }
}
pub fn edit_caller(e: &mut Payload) { edit(e); edit(e); }

pub enum Named { A { x: u8 }, B { x: u8 } }
fn bump(x: &mut u8) { *x = x.wrapping_add(5) }
pub fn edit_named(e: &mut Named) {
    match *e {
        Named::A { ref mut x } => bump(x),
        Named::B { ref mut x } => bump(x),
    }
}

pub enum G<T> { A(Vec<u8>), B(T) }
fn generic_helper(x: &mut Vec<u8>) { x[0] = x[0].wrapping_add(7) }
pub fn edit_g<T: Copy>(e: &mut G<T>) {
    match *e {
        G::A(ref mut p) => generic_helper(p),
        G::B(_) => {}
    }
}
pub fn edit_u8(e: &mut G<u8>) { edit_g(e) }
'''

ORACLE_MAIN = r'''
fn payload_vec(e: &Payload) -> Vec<u8> {
    match e { Payload::First(x) | Payload::Second(x) => x.clone() }
}
fn generic_vec(e: &G<u8>) -> Vec<u8> {
    match e { G::A(x) => x.clone(), G::B(_) => vec![] }
}
fn print_vec(name: &str, values: Vec<u8>) {
    print!("{name}");
    for value in values { print!(" {value}"); }
    println!();
}
fn main() {
    let mut first = Payload::First(vec![10, 20]);
    edit_caller(&mut first);
    print_vec("first", payload_vec(&first));
    let mut second = Payload::Second(vec![10, 20]);
    edit_caller(&mut second);
    print_vec("second", payload_vec(&second));
    let mut named = Named::A { x: 250 };
    edit_named(&mut named);
    println!("named {}", match named { Named::A { x } => x, Named::B { x } => x });
    let mut direct = G::A(vec![10]);
    edit_g::<u8>(&mut direct);
    print_vec("direct", generic_vec(&direct));
    let mut instance = G::A(vec![20]);
    edit_g::<u8>(&mut instance);
    print_vec("instance", generic_vec(&instance));
    let mut caller = G::A(vec![30]);
    edit_u8(&mut caller);
    print_vec("caller", generic_vec(&caller));
}
'''

NEGATIVE = r'''
pub enum Payload { First(Vec<u8>), Second(Vec<u8>) }
fn helper(x: &mut Vec<u8>) { x[0] += 1 }
pub fn alias(e: &mut Payload) {
    let r = &mut *e;
    match *r {
        Payload::First(ref mut p) => helper(p),
        Payload::Second(ref mut p) => helper(p),
    }
}
fn escape<'a>(x: &'a mut Vec<u8>, slot: &'a mut Option<&'a mut Vec<u8>>) { *slot = Some(x); }
pub fn escape_payload<'a>(e: &'a mut Payload, slot: &'a mut Option<&'a mut Vec<u8>>) {
    match *e {
        Payload::First(ref mut p) => escape(p, slot),
        Payload::Second(ref mut p) => escape(p, slot),
    }
}
'''


def u8_list(values):
    return "[" + ", ".join(f"{value}u8" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class EnumMutRefMatch(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1 failed=0", output)
        self.assertIn("refused=0", output)

    def test_mutable_enum_payloads_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = [int(value) for value in parts[1:]]

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["edit", "edit_caller", "edit_named", "edit_g", "edit_u8"]:
                self.assertIsNone(items[name]["todo"], name)
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["edit_g__u8"]["todo"])

            assertions = [
                "let first: Payload = Payload.First { field0: [10u8, 20u8] }",
                "edit_caller(mut first)",
                f"assert match first {{ .First {{ field0: x }} => x, .Second {{ .. }} => [] }} == {u8_list(rows['first'])}",
                "let second: Payload = Payload.Second { field0: [10u8, 20u8] }",
                "edit_caller(mut second)",
                f"assert match second {{ .Second {{ field0: x }} => x, .First {{ .. }} => [] }} == {u8_list(rows['second'])}",
                "let named: Named = Named.A { x: 250 }",
                "edit_named(mut named)",
                f"assert match named {{ .A {{ x: x }} => x, .B {{ .. }} => 0 }} == {rows['named'][0]}u8",
                "let direct: G<u8> = G<u8>.A { field0: [10u8] }",
                "edit_g<u8>(mut direct)",
                f"assert match direct {{ .A {{ field0: x }} => x, .B {{ .. }} => [] }} == {u8_list(rows['direct'])}",
                "let instance: G<u8> = G<u8>.A { field0: [20u8] }",
                "edit_g__u8(mut instance)",
                f"assert match instance {{ .A {{ field0: x }} => x, .B {{ .. }} => [] }} == {u8_list(rows['instance'])}",
                "let caller: G<u8> = G<u8>.A { field0: [30u8] }",
                "edit_u8(mut caller)",
                f"assert match caller {{ .A {{ field0: x }} => x, .B {{ .. }} => [] }} == {u8_list(rows['caller'])}",
            ]
            test = port / "enum_mut_ref_match_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"mutable enum payload writeback\" {\n    "
                + "\n    ".join(assertions)
                + "\n}\n"
            )
            self.check_and_native(root, port, test)

    def test_escaping_or_computed_aliases_stay_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["alias"]["todo"], "pattern")
            self.assertEqual(items["escape_payload"]["todo"], "pattern")


if __name__ == "__main__":
    unittest.main()
