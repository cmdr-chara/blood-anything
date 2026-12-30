"""Compare rustc's actual caller locations with the explicit Blood context."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
use std::panic::Location;
type Site = &'static Location<'static>;
#[track_caller]
pub fn get() -> Site { Location::caller() }
#[track_caller]
pub fn forward<T: Copy>(_value: T) -> Site { get() }
pub fn concrete() -> Site { forward(17u32) }
pub fn other() -> Site { Location::caller() }
macro_rules! via { () => { get() }; }
macro_rules! nested { () => { via!() }; }
pub fn wrapper() -> Site { nested!() }
pub fn unicode() -> Site { /* 水 */ get() }
pub fn closure() -> Site { let f = || get(); f() }
pub struct Marker;
impl Marker {
    #[track_caller]
    pub fn site(&self) -> Site { get() }
}
pub fn method() -> Site { Marker.site() }
pub fn indirect() -> Site { let f: fn() -> Site = get; f() }
pub fn invoke(f: fn() -> Site) -> Site { f() }
pub fn callback() -> Site { invoke(get) }
pub trait Tracked {
    #[track_caller]
    fn location(&self) -> Site;
}
impl Tracked for Marker {
    fn location(&self) -> Site { Location::caller() }
}
pub fn generic<T: Tracked>(x: &T) -> Site { x.location() }
pub fn qualified<T: Tracked>(x: &T) -> Site { Tracked::location(x) }
pub fn direct() -> Site { generic(&Marker) }
pub fn main() {
    for loc in [concrete(), other(), wrapper(), method(), unicode(), closure()] {
        println!("{} {} {}", loc.file(), loc.line(), loc.column());
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CallerLocation(unittest.TestCase):
    def test_direct_generic_specialized_method_and_macro(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source = root / "sites.rs"
            port = root / "port"
            source.write_text(SOURCE)
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", source, "-o", exe], check=True)
            locations = subprocess.check_output([exe], text=True).splitlines()
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(todos["indirect"])
            self.assertIsNone(todos["invoke"])
            self.assertIsNotNone(todos["callback"])
            for name in ("Marker_location", "generic", "qualified"):
                self.assertEqual(todos[name], "track_caller trait operation", name)
            self.assertIsNotNone(todos["direct"])
            tests = ["namespace baport"]
            names = ["concrete", "other", "wrapper", "method", "unicode", "closure"]
            for name, location in zip(names, locations, strict=True):
                file, line, column = location.rsplit(" ", 2)
                tests.extend([
                    f'test "{name} caller" {{',
                    f'    let site = BaLocation {{ file: {json.dumps(file)}, line: {line}u32, column: {column}u32 }}',
                ])
                calls = [f"{name}()"]
                if name == "concrete":
                    calls.extend(["get(site)", "forward<u32>(17u32, site)", "forward__u32(17u32, site)"])
                for i, call in enumerate(calls):
                    tests.append(f"    let got{i} = {call}")
                    for field in ("file", "line", "column"):
                        tests.append(f"    assert got{i}.{field} == site.{field}")
                tests.append("}")
            (port / "sites_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--all-errors", "--db", root / "check.db"],
                           cwd=port, env=env, check=True)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", output)
