import json
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "python3",
    "/tmp/ba-extwit/skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]

DEP = '''
pub trait NumVisitorT: Sized {
    type Err;
    fn visit_num(self, x: i128) -> Result<i128, Self::Err>;
}

pub struct De<V> {
    pub visitor: V,
    pub rounds: u32,
}

pub trait DeserializerT: Sized {
    type V: NumVisitorT;
    fn deserialize_any(self, x: i128, scale: i128) -> Result<i128, <Self::V as NumVisitorT>::Err>;
}

impl<V: NumVisitorT> DeserializerT for De<V> {
    type V = V;
    // Acyclic, with i128 flowing as pure data: structured evaluation must
    // carry the visitor move exactly, with no witness dispatch and no clone
    // of anything a move semantics would consume.
    fn deserialize_any(self, x: i128, scale: i128) -> Result<i128, V::Err> {
        let base = (scale.max(0) as u64) + self.rounds as u64;
        let _ = x;
        let wide = base as i128;
        if base > 100 {
            self.visitor.visit_num(wide)
        } else {
            self.visitor.visit_num(wide)
        }
    }
}
'''

APP = '''
pub struct NumError;
pub struct NumVisitor;

impl afdep::NumVisitorT for NumVisitor {
    type Err = NumError;
    fn visit_num(self, x: i128) -> Result<i128, NumError> {
        if x == 5 {
            Err(NumError)
        } else {
            Ok(x)
        }
    }
}

pub fn probe(x: u32) -> u32 {
    let de = afdep::De { visitor: NumVisitor, rounds: x % 4 };
    match afdep::DeserializerT::deserialize_any(de, (x % 200) as i128, 3) {
        Ok(v) => (v % 1000) as u32,
        Err(_) => 777,
    }
}

pub fn probe_indirect(x: u32) -> u32 {
    probe(x) + probe(x / 2)
}
'''

APP_DROP = '''
pub struct NumError;
pub struct DropVisitor {
    pub tag: u32,
}
impl Drop for DropVisitor {
    fn drop(&mut self) {}
}
impl afdep::NumVisitorT for DropVisitor {
    type Err = NumError;
    fn visit_num(self, x: i128) -> Result<i128, NumError> {
        let _ = self.tag;
        if x == 5 { Err(NumError) } else { Ok(x) }
    }
}

pub fn probe_drop(x: u32) -> u32 {
    let de = afdep::De { visitor: DropVisitor { tag: x }, rounds: x % 4 };
    match afdep::DeserializerT::deserialize_any(de, (x % 200) as i128, 3) {
        Ok(v) => (v % 1000) as u32,
        Err(_) => 777,
    }
}
'''

APP_CELL = '''
pub struct NumError;
pub struct CellVisitor {
    pub tag: std::cell::Cell<u32>,
}
impl afdep::NumVisitorT for CellVisitor {
    type Err = NumError;
    fn visit_num(self, x: i128) -> Result<i128, NumError> {
        let _ = self.tag.get();
        if x == 5 { Err(NumError) } else { Ok(x) }
    }
}

pub fn probe_cell(x: u32) -> u32 {
    let de = afdep::De { visitor: CellVisitor { tag: std::cell::Cell::new(x) }, rounds: x % 4 };
    match afdep::DeserializerT::deserialize_any(de, (x % 200) as i128, 3) {
        Ok(v) => (v % 1000) as u32,
        Err(_) => 777,
    }
}
'''


def build_crates(root: Path, app_source: str) -> Path:
    dep = root / "dep"
    app = root / "app"
    (dep / "src").mkdir(parents=True)
    (app / "src").mkdir(parents=True)
    (dep / "Cargo.toml").write_text(
        '[package]\nname = "afdep"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (dep / "src/lib.rs").write_text(DEP)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "afapp"\nversion = "0.1.0"\nedition = "2021"\n'
        "\n[dependencies]\nafdep = { path = \"../dep\" }\n"
    )
    (app / "src/lib.rs").write_text(app_source)
    return app / "Cargo.toml"


class AffineInstance(unittest.TestCase):
    def translate(self, root: Path, app_source: str):
        manifest = build_crates(root, app_source)
        out = root / "out"
        subprocess.run(CLI + [str(manifest), str(out)], capture_output=True, timeout=280)
        return json.loads((out / "translation.json").read_text()), out

    def test_visitor_chain_both_result_branches(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), APP)
            probe = next(f for f in data["functions"] if f["name"] == "probe")
            self.assertIsNone(probe.get("todo"), probe.get("todo"))
            indirect = next(f for f in data["functions"] if f["name"] == "probe_indirect")
            self.assertIsNone(indirect.get("todo"), indirect.get("todo"))
            inst = next(
                (i for i in data.get("instances", []) if "deserialize_any" in i["name"]), None
            )
            if inst is not None:
                self.assertIsNone(inst.get("todo"), inst.get("todo"))
            port = (out / "port.blood").read_text()
            # No witness dispatch anywhere: the resolution is the concrete
            # local method regardless of the transport path.
            self.assertNotIn("BaTrait_afdep_NumVisitorT", port)
            check = subprocess.run(
                ["blood", "check", "port.blood"],
                cwd=out, capture_output=True, timeout=120,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(check.returncode, 0, check.stderr.decode()[:300])
            test = out / "direct_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "diff" {\n'
                "    assert probe(0u32) == 3u32\n"
                "    assert probe(50u32) == 777u32\n"
                "    assert probe(150u32) == 777u32\n"
                "    assert probe(199u32) == 6u32\n"
                "    assert probe(7u32) == 6u32\n"
                "    assert probe(100u32) == 3u32\n"
                "    assert probe_indirect(100u32) == 780u32\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
                capture_output=True, timeout=240, cwd=out,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            report = json.loads(run.stdout)
            self.assertEqual(report.get("passed"), 1, run.stdout[:400])
            self.assertEqual(report.get("failed"), 0)

    def test_drop_visitor_stays_todo(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, _ = self.translate(Path(tmp), APP_DROP)
            probe = next(f for f in data["functions"] if f["name"] == "probe_drop")
            self.assertIsNotNone(probe.get("todo"), "drop type must not translate")

    def test_cell_visitor_stays_todo(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), APP_CELL)
            probe = next(f for f in data["functions"] if f["name"] == "probe_cell")
            self.assertIsNotNone(probe.get("todo"), "interior mutability must stay rejected")
            check = subprocess.run(
                ["blood", "check", "port.blood"],
                cwd=out, capture_output=True, timeout=120,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(check.returncode, 0, check.stderr.decode()[:300])


if __name__ == "__main__":
    unittest.main()
