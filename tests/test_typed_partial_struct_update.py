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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


DEP_DERIVED = r'''
use std::sync::Arc;

#[derive(Clone)]
pub struct Prefilter {
    imp: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone, Default)]
pub struct Config {
    a: Option<u64>,
    b: Option<u8>,
    hidden: Option<Option<Prefilter>>,
}

impl Config {
    pub fn new() -> Config {
        Config { a: Some(1), b: Some(2), hidden: None }
    }
    pub fn hide_payload(self) -> Config {
        Config { hidden: Some(Some(Prefilter { imp: Arc::new(|| ()) })), ..self }
    }
    pub fn set_a(self, x: u64) -> Config {
        Config { a: Some(x), ..self }
    }
    pub fn set_b(self, x: u8) -> Config {
        Config { b: Some(x), ..self }
    }
    pub fn a(&self) -> u64 { self.a.unwrap() }
    pub fn b(&self) -> u8 { self.b.unwrap() }
    pub fn hide_outer(self) -> Config {
        Config { hidden: Some(None), ..self }
    }
    pub fn has_hidden(&self) -> bool { self.hidden.is_some() }
}
'''

DEP_MANUAL_CLONE = DEP_DERIVED.replace("#[derive(Clone, Default)]\npub struct Config", "#[derive(Default)]\npub struct Config") + r'''
impl Clone for Config {
    fn clone(&self) -> Config {
        Config { a: self.a, b: self.b, hidden: self.hidden.clone() }
    }
}
'''

APP_SOURCE = r'''
use partialdep::Config;

pub struct Builder {
    cfg: Config,
    count: u64,
}

pub struct Slot<T> {
    pub value: T,
    hidden: Option<Option<partialdep::Prefilter>>,
}

impl<T> Slot<T> {
    pub fn new(value: T) -> Slot<T> {
        Slot { value, hidden: None }
    }
}

pub fn new_builder() -> Builder {
    Builder { cfg: Config::new(), count: 0 }
}

pub fn new_default_builder() -> Builder {
    let cfg = Config::default().set_a(3).set_b(4);
    Builder { cfg, count: 0 }
}

pub fn make_slot<T>(value: T) -> Slot<T> {
    Slot::new(value)
}

pub fn read_slot(slot: &Slot<u64>) -> u64 {
    slot.value
}

pub fn set_both(builder: &mut Builder, a: u64, b: u8) -> &mut Builder {
    builder.cfg = builder.cfg.clone().set_a(a).set_b(b);
    builder.count += 1;
    builder
}

pub fn read(builder: &Builder) -> (u64, u8, u64) {
    (builder.cfg.a(), builder.cfg.b(), builder.count)
}

pub fn set_effect(builder: &mut Builder, mark: &mut u8) -> u8 {
    builder.cfg = builder.cfg.clone().set_a({ *mark += 1; 7 }).set_b({ *mark += 10; 9 });
    builder.count += 1;
    *mark
}

pub fn hide(builder: &mut Builder) {
    builder.cfg = builder.cfg.clone().hide_outer();
}

pub fn hide_payload(builder: &mut Builder) {
    builder.cfg = builder.cfg.clone().hide_payload();
}

pub fn hidden(builder: &Builder) -> bool {
    builder.cfg.has_hidden()
}
'''

ORACLE_SOURCE = r'''
fn main() {
    println!("initial|{:?}", partialapp::read(&partialapp::new_builder()));
    println!("default|{:?}", partialapp::read(&partialapp::new_default_builder()));
    println!("slot|{}", partialapp::read_slot(&partialapp::make_slot(5u64)));
    let mut builder = partialapp::new_builder();
    partialapp::set_both(&mut builder, 7, 9);
    println!("first|{:?}", partialapp::read(&builder));
    partialapp::set_both(&mut builder, 8, 4);
    println!("second|{:?}", partialapp::read(&builder));

    let mut builder = partialapp::new_builder();
    let mut mark = 0u8;
    let seen = partialapp::set_effect(&mut builder, &mut mark);
    println!("effect|{seen}|{mark}|{:?}", partialapp::read(&builder));
}
'''

INITIAL_BUILDER = 'BuilderView { cfg: Ext_partialdep__ConfigView { a: (Option<u64>).Some(1u64), b: (Option<u8>).Some(2u8) }, count: 0u64 }'


def write_crate(root: Path, name: str, source: str, dependency: str = ""):
    crate = root / name
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n{dependency}'
    )
    (crate / "src/lib.rs").write_text(source)
    return crate


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedPartialStructUpdate(unittest.TestCase):
    def translate(self, root: Path, dep_source: str, target: str):
        write_crate(root, "partialdep", dep_source)
        app = write_crate(
            root,
            "partialapp",
            APP_SOURCE,
            '[dependencies]\npartialdep={path="../partialdep"}\n',
        )
        port = root / target
        subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
        return app, port

    def test_struct_update_carries_only_represented_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app, port = self.translate(root, DEP_DERIVED, "port")

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\npartialapp={path="../partialapp"}\n'
            )
            (oracle_crate / "src/main.rs").write_text(ORACLE_SOURCE)
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--manifest-path", oracle_crate / "Cargo.toml"],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("initial|(1, 2, 0)", oracle.stdout)
            self.assertIn("default|(3, 4, 0)", oracle.stdout)
            self.assertIn("slot|5", oracle.stdout)
            self.assertIn("first|(7, 9, 1)", oracle.stdout)
            self.assertIn("second|(8, 4, 2)", oracle.stdout)
            self.assertIn("effect|11|11|(7, 9, 1)", oracle.stdout)

            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["new_builder", "new_default_builder", "make_slot", "read_slot", "set_both", "read", "set_effect"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["hide"]["todo"])
            self.assertIsNotNone(items["hide_payload"]["todo"])
            self.assertIsNotNone(items["hidden"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text(f'''namespace baport

test "constructors use the rust default state" {{
    assert read(new_builder()) == (1u64, 2u8, 0u64)
    assert read(new_default_builder()) == (3u64, 4u8, 0u64)
    assert read_slot(make_slot<u64>(5u64)) == 5u64
}}

test "struct update preserves unrelated represented state" {{
    let builder: BuilderView = {INITIAL_BUILDER}
    set_both(mut builder, 7u64, 9u8)
    assert read(builder) == (7u64, 9u8, 1u64)
    set_both(mut builder, 8u64, 4u8)
    assert read(builder) == (8u64, 4u8, 2u64)
}}

test "effects remain visible and the receiver is reusable" {{
    let builder: BuilderView = {INITIAL_BUILDER}
    let mark: u8 = 0u8
    assert set_effect(mut builder, mut mark) == 11u8
    assert mark == 11u8
    assert read(builder) == (7u64, 9u8, 1u64)
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=3 passed=3", result.stdout + result.stderr)

    def test_handwritten_clone_is_not_erased(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, port = self.translate(root, DEP_MANUAL_CLONE, "manual-port")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIn("handwritten Clone", items["set_both"]["todo"])
            self.assertIn("handwritten Clone", items["set_effect"]["todo"])
            subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "manual-check"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )


if __name__ == "__main__":
    unittest.main()
