import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
BEVY = Path(os.environ.get("BA_BEVY_CHECKOUT", SKILL.parents[2] / "clones/bevy")).resolve()
ECS = BEVY / "crates/bevy_ecs/Cargo.toml"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

SOURCE = r'''
pub trait Source: Copy {
    type Value: Copy;
    fn hidden(self) -> impl Copy + Into<u32>;
    fn nested(self) -> Option<impl Copy> { Some(self.hidden()) }
    fn offset() -> u64;
}
pub trait Reader: Source {
    fn read(self) -> Self::Value;
}
impl Source for u32 {
    type Value = u64;
    fn hidden(self) -> impl Copy + Into<u32> { self.wrapping_add(1) }
    fn offset() -> u64 { 41 }
}
impl Reader for u32 {
    fn read(self) -> u64 { self as u64 + 31 }
}
pub fn select<T: Reader>(item: T) -> T::Value { item.read() }
pub fn concrete(item: u32) -> u64 { select(item) }
pub fn offset<T: Source>(_: T) -> u64 { T::offset() }
pub fn erased<T: Source>(item: T) -> impl Copy { item.hidden() }
pub fn consume<T: Source>(item: T) -> u64 { let _x = item.hidden(); 42 }
pub fn nested<T: Source>(item: T) -> bool { item.nested().is_some() }
pub fn pass<T: Copy>(_: T) -> u64 { 99 }
pub fn forward<T: Source>(item: T) -> u64 { pass(item.hidden()) }
pub fn chained<T: Source>(item: T) -> u32 { item.hidden().into() }
pub trait Stream {
    fn values(self) -> impl Iterator<Item = u32>;
}
pub fn first<T: Stream>(stream: T) -> Option<u32> { stream.values().next() }
pub fn observed(count: &mut u32) -> u64 {
    select({ *count += 1; *count })
}
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for x in [0u32, 7, 1 << 31, u32::MAX] {
        println!("test \"named projection {x}\" {{");
        println!("    assert u32_hidden({x}) == {}u32", Into::<u32>::into(x.hidden()));
        println!("    assert u32_offset() == {}u64", u32::offset());
        println!("    assert u32_read({x}) == {}u64", x.read());
        println!("    assert select<u64, u32>(move {x}) == {}u64", select(x));
        println!("    assert select__u32({x}) == {}u64", select::<u32>(x));
        println!("    assert concrete({x}) == {}u64", concrete(x));
        println!("    assert offset<u64, u32>(move {x}) == {}u64", offset(x));
        let mut calls = 0;
        println!("    let calls = 0u32");
        println!("    assert observed(mut calls) == {}u64", observed(&mut calls));
        println!("    assert calls == {calls}u32");
        println!("}}");
    }
}
'''


BEVY_ORACLE = r'''
use bevy_ecs::change_detection::{ComponentTicks, Tick};
use bevy_ecs::entity::EntityGeneration;
use bevy_ecs::schedule::{ApplyDeferred, IntoSystemSet, SystemTypeSet};

fn main() {
    println!("namespace baport");
    let max = Tick::MAX.get();
    for (i, (insert, last, now)) in [
        (0, 0, 0), (1, 0, 2), (1, 1, 2), (1, 2, 3),
        (u32::MAX, u32::MAX-1, 1), (0, u32::MAX, 0),
        (1, 0, max), (1, 0, max+1), (0, 1, u32::MAX), (u32::MAX, 0, 0),
    ].into_iter().enumerate() {
        let mut tick = Tick::new(insert);
        let last_tick = Tick::new(last);
        let present = Tick::new(now);
        let mut ticks = ComponentTicks::new(tick);
        let t = "change_detection__tick__Tick";
        let c = "change_detection__tick__ComponentTicks";
        println!("test \"change detection {i}\" {{");
        println!("    let tick = {t}_new({insert})");
        println!("    let last = {t}_new({last})");
        println!("    let now = {t}_new({now})");
        println!("    let ticks = {c}_new(tick)");
        println!("    assert {t}_get(tick) == {}u32", tick.get());
        println!("    assert {t}_is_newer_than(tick, last, now) == {}", tick.is_newer_than(last_tick, present));
        println!("    assert {c}_is_added(ticks, last, now) == {}", ticks.is_added(last_tick, present));
        println!("    assert {c}_is_changed(ticks, last, now) == {}", ticks.is_changed(last_tick, present));
        tick.set(now);
        ticks.set_changed(tick);
        println!("    {t}_set_2(mut tick, {now})");
        println!("    {c}_set_changed(mut ticks, tick)");
        println!("    assert {t}_get(tick) == {}u32", tick.get());
        println!("    assert {c}_is_changed(ticks, last, now) == {}", ticks.is_changed(last_tick, present));
        println!("    assert {c}_is_added(ticks, last, now) == {}", ticks.is_added(last_tick, present));
        println!("}}");
    }
    for (bits, delta) in [(0, 0), (7, 42), (u32::MAX, 1), (1, u32::MAX), (u32::MAX, u32::MAX)] {
        let generation = EntityGeneration::from_bits(bits);
        let (next, alias) = generation.after_versions_and_could_alias(delta);
        let g = "entity__EntityGeneration";
        println!("test \"entity {bits} plus {delta}\" {{");
        println!("    let original = {g}_from_bits({bits})");
        println!("    let advanced = {g}_after_versions_and_could_alias(original, {delta})");
        println!("    assert {g}_to_bits(advanced.0) == {}u32", next.to_bits());
        println!("    assert advanced.1 == {alias}");
        println!("    assert {g}_to_bits({g}_after_versions(original, {delta})) == {}u32", generation.after_versions(delta).to_bits());
        println!("}}");
    }
    let set: SystemTypeSet<ApplyDeferred> = ApplyDeferred.into_system_set();
    let same = set == ApplyDeferred.into_system_set();
    let s = "schedule__set__SystemTypeSet_T";
    println!("test \"system set witness\" {{");
    println!("    let generic = {s}__new<BaMarker_ApplyDeferred>()");
    println!("    let instance = {s}__new__schedule__executor__ApplyDeferred()");
    println!("    let caller = schedule__executor__ApplyDeferred_into_system_set(move ApplyDeferred {{}})");
    println!("    assert {s}__eq<BaMarker_ApplyDeferred>(generic, caller) == {same}");
    println!("    assert {s}__eq<BaMarker_ApplyDeferred>(instance, caller) == {same}");
    println!("}}");
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class OpaqueTraitReturns(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, source):
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        return json.loads((self.port / "translation.json").read_text())

    def compare(self, oracle, count, *args):
        source = self.root / "oracle.rs"
        source.write_text(oracle)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                        source, "-o", exe, *args], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "--db", self.root / "check", "check", "--all-errors"],
                       cwd=self.port, env=env, check=True)
        output = subprocess.check_output(
            ["blood", "--db", self.root / "native", "test", "--engine", "native"],
            cwd=self.port, env=env, text=True, stderr=subprocess.STDOUT,
        )
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output)

    def test_named_projection_and_opaque_siblings(self):
        source = self.root / "input.rs"
        source.write_text(SOURCE)
        report = self.translate(source)
        items = {item["name"]: item["todo"] for item in report["functions"] + report["instances"]}
        for name in ["u32_hidden", "u32_offset", "u32_read", "select", "select__u32",
                     "concrete", "offset", "observed"]:
            self.assertIsNone(items[name], name)
        for name in ["erased", "consume", "nested", "forward", "chained", "first"]:
            self.assertEqual(items[name], "opaque trait method return", name)
        self.compare(SOURCE + ORACLE, 4)

    @unittest.skipUnless(ECS.is_file(), "set BA_BEVY_CHECKOUT to Bevy v0.18.1")
    def test_bevy_ecs(self):
        report = self.translate(ECS)
        items = {item["name"]: item for item in report["functions"] + report["instances"]}
        self.assertIsNone(items["___component_ids"]["todo"])
        self.assertEqual(items["_B___component_ids"]["todo"], "opaque trait method return")
        self.assertEqual(items["component__ComponentIdFor_____T__deref"]["todo"],
                         "overloaded loan wrapper field")
        caller = items["schedule__executor__ApplyDeferred_into_system_set"]
        self.assertIn("schedule__set__SystemTypeSet_T__new__schedule__executor__ApplyDeferred",
                      caller["calls"])

        # Build the original package with the same workspace and default features.
        # Cargo's artifact paths also work with per-package build directories.
        messages = subprocess.check_output([
            "rustup", "run", TOOLCHAIN, "cargo", "build", "--manifest-path", ECS,
            "--lib", "--message-format=json", "--target-dir", self.root / "rust-build",
        ], text=True, cwd=ECS.parent)
        args = []
        dependencies = set()
        for event in map(json.loads, messages.splitlines()):
            if event["reason"] != "compiler-artifact":
                continue
            for path in event["filenames"]:
                dependencies.add(Path(path).parent)
                # The pinned nightly can store full metadata separately from
                # the rlib. Give rustc both artifacts reported by Cargo.
                if event["target"]["name"] == "bevy_ecs":
                    args.extend(["--extern", f"bevy_ecs={path}"])
        for directory in sorted(dependencies):
            args.extend(["-L", f"dependency={directory}"])
        self.compare(BEVY_ORACLE, 16, *args)
