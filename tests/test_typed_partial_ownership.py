import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed_partial_struct_update import (
    CLI, DEP_ARC_DERIVED, TOOLCHAIN, installed, write_crate,
)


DEP = DEP_ARC_DERIVED + r'''
impl Config {
    pub fn write(mut self, x: u64, y: u8) -> Config {
        self.a = Some(x);
        self.b = Some(y);
        self
    }
    pub fn overwrite_hidden(mut self) -> Config {
        self.hidden = Some(None);
        self
    }
}
impl Drop for Prefilter {
    fn drop(&mut self) { (self.imp)(); }
}

pub fn occupied(f: std::sync::Arc<dyn Fn() + Send + Sync>) -> Config {
    Config { hidden: Some(Some(Prefilter { imp: f })), ..Config::new() }
}

pub fn discard(value: Config) -> u64 {
    let other = value.set_a(5);
    other.a()
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { panic!("guard dropped") }
}
struct Wrapper { _guard: Guard }
pub fn temporary() -> u64 {
    let _wrapped = Wrapper { _guard: Guard };
    9
}
'''

APP = r'''
use partialdep::Config;

#[derive(Clone)]
struct Owner { cfg: Config }

fn create() -> Owner { Owner { cfg: Config::new() } }

fn update(owner: &mut Owner, n: u64, b: u8) {
    owner.cfg = owner.cfg.clone().set_a(n).set_b(b);
}

fn read(cfg: &Config) -> (u64, u8) { (cfg.a(), cfg.b()) }

pub fn run(n: u64) -> (u64, u8, u64, u8) {
    let mut owner = create();
    update(&mut owner, n, 7);
    let (saved, before) = read(&owner.cfg);
    update(&mut owner, 42, 8);
    let (after, last) = read(&owner.cfg);
    (saved, before, after, last)
}

pub fn transfer(value: Config) -> Config { value.set_a(3) }
pub fn write_unknown(value: Config) -> Config { value.write(7, 5) }
pub fn write_hidden() -> Config { Config::new().overwrite_hidden() }
pub fn direct(n: u64, trace: &mut u8) -> (u64, u64, u8) {
    let mut owner = create();
    owner.cfg = owner.cfg.clone()
        .write({ *trace += 1; n }, { *trace *= 3; *trace });
    let (first, _) = read(&owner.cfg);
    owner.cfg = owner.cfg.clone().set_a(42);
    let (last, b) = read(&owner.cfg);
    (first, last, b)
}
pub fn discard(value: Config) -> u64 { partialdep::discard(value) }
pub fn replace(value: &mut Config) { *value = Config::new(); }
pub fn temporary() -> u64 { partialdep::temporary() }
'''

ORACLE = r'''
use std::sync::{Arc, atomic::{AtomicUsize, Ordering::SeqCst}};
fn main() {
    assert_eq!(partialapp::run(11), (11, 7, 42, 8));
    let mut trace = 2;
    assert_eq!(partialapp::direct(12, &mut trace), (12, 42, 9));
    assert_eq!(trace, 9);
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    let mut value = partialdep::occupied(Arc::new(move || {
        counter.fetch_add(1, SeqCst);
    }));
    let transferred = partialapp::write_unknown(partialapp::transfer(value.clone()));
    assert_eq!(count.load(SeqCst), 0);
    assert_eq!(partialapp::discard(transferred), 5);
    assert_eq!(count.load(SeqCst), 1);
    partialapp::replace(&mut value);
    assert_eq!(count.load(SeqCst), 2);
    assert!(std::panic::catch_unwind(partialapp::temporary).is_err());
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class PartialOwnership(unittest.TestCase):
    def project(self, root, app=APP, dep=DEP):
        write_crate(root, "partialdep", dep)
        return write_crate(root, "partialapp", app, '[dependencies]\npartialdep={path="../partialdep"}\n')

    def translate(self, app):
        port = app.parent / "port"
        subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
        report = json.loads((port / "translation.json").read_text())
        return {item["name"]: item["todo"] for item in report["functions"]}

    def test_empty_owner_and_observable_replacement(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = self.project(root)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=app, check=True)
            (app / "src/main.rs").unlink()
            todos = self.translate(app)
            for name in ("create", "update", "run", "direct"):
                self.assertIsNone(todos[name], name)
            for name in ("transfer", "write_unknown", "write_hidden", "discard", "replace", "temporary"):
                self.assertIsNotNone(todos[name], name)

            port = root / "port"
            (port / "behavior.blood").write_text('''namespace baport

test "private owner" {
    assert run(11) == (11u64, 7u8, 42u64, 8u8)
    let trace: u8 = 2
    assert direct(12, mut trace) == (12u64, 42u64, 9u8)
    assert trace == 9
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env, text=True,
            )
            self.assertTrue(json.loads(checked)["ok"])
            tested = subprocess.check_output(
                ["blood", "test", "--engine", "native"], cwd=port, env=env, text=True,
            )
            self.assertIn("executed=1 passed=1", tested)

    def test_unproven_sources_and_aliases(self):
        for change in (
            "fn inject(cfg: Config) -> Owner { Owner { cfg } }",
            "fn leak(x: &mut Owner) -> &mut Config { &mut x.cfg }",
            "fn alias(x: &mut Owner) { (|| replace(&mut x.cfg))() }",
            "fn destructure(Owner { cfg }: &mut Owner) -> &mut Config { cfg }",
            "fn cross(x: &mut Owner, y: &Owner) { x.cfg = y.cfg.clone(); }",
            "fn populate(x: &mut Owner) { x.cfg = x.cfg.clone().hide_outer(); }",
            "fn overwrite(x: &mut Owner) { x.cfg = x.cfg.clone().overwrite_hidden(); }",
        ):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as tmp:
                app = self.project(Path(tmp), APP + change)
                self.assertIsNotNone(self.translate(app)["update"])

    def test_forged_derive(self):
        dep = DEP.replace("#[derive(Clone)]\npub struct Config", "pub struct Config") + r'''
#[automatically_derived]
impl Clone for Config {
    fn clone(&self) -> Config { panic!("observable") }
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            app = self.project(Path(tmp), dep=dep)
            self.assertIsNotNone(self.translate(app)["update"])

    def test_destructor_on_partial_owner_even_with_none(self):
        dep = r'''
#[derive(Clone)]
pub struct Config { n: u64, hidden: Option<std::sync::Arc<dyn Fn()>> }
impl Config {
    pub fn new() -> Self { Self { n: 1, hidden: None } }
    pub fn read(&self) -> u64 { self.n }
}
impl Drop for Config {
    fn drop(&mut self) { panic!("owner dropped") }
}
'''
        app = r'''
use partialdep::Config;
struct Owner { cfg: Config }
fn create() -> Owner { Owner { cfg: Config::new() } }
fn update(x: &mut Owner) { x.cfg = x.cfg.clone(); }
fn read(x: &Owner) -> u64 { x.cfg.read() }
'''
        with tempfile.TemporaryDirectory() as tmp:
            todos = self.translate(self.project(Path(tmp), app, dep))
            self.assertIsNotNone(todos["create"])
            self.assertIsNotNone(todos["update"])
