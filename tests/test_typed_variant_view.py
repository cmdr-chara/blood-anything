"""Partial shared enum payloads are snapshots of one proven projection."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = """
use std::rc::Rc;
#[derive(Clone)]
pub struct Data { pub score: f32, pub name: String }
pub struct Effect(i32);
impl Clone for Effect {
    fn clone(&self) -> Self { panic!("custom clone") }
}
pub enum Kind { User(Box<Data>), Other(Rc<u8>), Code(i32), Hidden(Effect) }
pub struct Record { pub id: u8, kind: Kind }
impl Record {
    pub fn data(&self) -> Option<&Data> { match &self.kind { Kind::User(v) => Some(v), _ => None } }
    pub fn code(&self) -> Option<&i32> { match &self.kind { Kind::Code(v) => Some(v), _ => None } }
    pub fn user(&self) -> bool { matches!(self.kind, Kind::User(_)) }
    pub fn score(&self) -> f32 { self.data().map_or(0.0, |v| v.score) }
    pub fn positive(&self) -> bool { self.data().is_some_and(|v| v.score > 0.0) }
    pub fn hidden(&self) -> Option<&Effect> {
        match &self.kind { Kind::Hidden(v) => Some(v), _ => None }
    }
    pub fn guarded(&self) -> Option<&Data> {
        match &self.kind { Kind::User(v) if v.score > 0.0 => Some(v), _ => None }
    }
    pub fn different(&self) -> Option<&i32> {
        match &self.kind { Kind::Code(_) => Some(&42), _ => None }
    }
    pub fn mutates(&mut self) -> Option<&mut i32> {
        match &mut self.kind { Kind::Code(v) => Some(v), _ => None }
    }
}
"""

ORACLE = r"""
fn main() {
    let data = |score| Kind::User(Box::new(Data { score, name: "è".into() }));
    println!("namespace baport");
    for (i, kind) in [
        data(1.0), data(-0.0), data(f32::from_bits(0x7fc01234)),
        Kind::Other(Rc::new(9)), Kind::Code(-32), Kind::Hidden(Effect(5)),
    ].into_iter().enumerate() {
        let record = Record { id: 1, kind };
        let (tag, user, code) = match &record.kind {
            Kind::User(v) => (0, format!(".Some(Data {{ score: f32.from_bits({}u32), name: {:?} }})",
                                      v.score.to_bits(), v.name), ".None".into()),
            Kind::Other(_) => (1, ".None".into(), ".None".into()),
            Kind::Code(n) => (2, ".None".into(), format!(".Some({n}i32)")),
            Kind::Hidden(_) => (3, ".None".into(), ".None".into()),
        };
        println!("test \"optional payload {i}\" {{");
        println!("    let r = RecordView {{ id: 1u8, kind: {tag}u64, baVariant_1_User: {user}, baVariant_1_Code: {code} }}");
        println!("    assert Record_user(r) == {}", record.user());
        println!("    assert Record_score(r).to_bits() == {}u32", record.score().to_bits());
        println!("    assert Record_positive(r) == {}", record.positive());
        match record.data() {
            Some(d) => println!("    assert match Record_data(r) {{ .Some(v) => v.name == {:?}, .None => false }}", d.name),
            None => println!("    assert Record_data(r).is_none()"),
        }
        match record.code() {
            Some(n) => println!("    assert match Record_code(r) {{ .Some(v) => v == {n}, .None => false }}"),
            None => println!("    assert Record_code(r).is_none()"),
        }
        println!("}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VariantView(unittest.TestCase):
    def test_partial_variant(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = root / "source.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            translated = {item["name"] for item in report["functions"] if not item["todo"]}
            methods = {name for name in translated if name.startswith("Record_")}
            self.assertEqual(methods, {"Record_data", "Record_code", "Record_user",
                                       "Record_score", "Record_positive"})
            runner = root / "runner.rs"
            runner.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", runner, "-o", binary], check=True)
            (port / "variant_test.blood").write_bytes(subprocess.check_output([binary]))
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, text=True,
            )
            self.assertIn("picked=6 executed=6 passed=6 failed=0 skipped=0 refused=0", result)


if __name__ == "__main__":
    unittest.main()
