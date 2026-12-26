"""Compare the epoch clock service and lossless Duration conversions to Rust."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
use std::time::{SystemTime, UNIX_EPOCH, Duration};
pub fn elapsed() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
pub fn micros() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as i64 / 1000).unwrap_or(-1)
}
pub fn signed() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => (e.duration().as_millis() as i64).wrapping_neg()
    }
}
pub fn read(d: Duration) -> (u128, u128, u128) { (d.as_nanos(), d.as_micros(), d.as_millis()) }
pub fn generic<T: Copy>(fallback: i64, _x: T) -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(fallback, |d| d.as_nanos() as i64)
}
pub fn wrapper() -> i64 { generic(77, 3u8) }
pub fn eager() -> (i64, i64) {
    let mut count = 0;
    let value = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_or({ count += 1; -2 }, |d| d.as_secs() as i64);
    (value, count)
}
pub fn other_epoch() -> bool {
    SystemTime::now().duration_since(SystemTime::now()).is_ok()
}
pub fn effect_epoch(count: &mut u32) -> bool {
    SystemTime::now().duration_since({ *count += 1; UNIX_EPOCH }).is_ok()
}
pub fn indirect() -> bool {
    let f: fn() -> SystemTime = SystemTime::now;
    f().duration_since(UNIX_EPOCH).is_ok()
}
pub fn capture(x: Result<u32, u32>, y: u32) -> u32 { x.map_or(1, |a| a + y) }
'''

ORACLE = r'''
thread_local! { static NOW: std::cell::Cell<SystemTime> = std::cell::Cell::new(UNIX_EPOCH); }
fn injected() -> SystemTime { NOW.get() }
fn main() {
    for secs in [0, 1, 1_700_000_000, u32::MAX as u64, 1 << 32, u64::MAX] {
        for nanos in [0, 999, 1000, 999_999, 1_000_000, 999_999_999] {
            let d = Duration::new(secs, nanos);
            let (ns, us, ms) = read(d);
            println!("wide {secs} {nanos} {ns} {us} {ms}");
            for t in [UNIX_EPOCH.checked_add(d), UNIX_EPOCH.checked_sub(d)].into_iter().flatten() {
                NOW.set(t);
                let (sign, mag) = match t.duration_since(UNIX_EPOCH) {
                    Ok(d) => ("Ok", d), Err(e) => ("Err", e.duration())
                };
                let (value, count) = eager();
                println!("{sign} {} {} {} {} {} {} {value} {count}", mag.as_secs(),
                    mag.subsec_nanos(), elapsed(), micros(), signed(), wrapper());
            }
        }
    }
}
'''


def wide(value):
    n = int(value)
    return f"({n & ((1 << 64) - 1)}u64, {n >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Clock(unittest.TestCase):
    def test_implicit_service_payloads(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "implicit.rs"
            port = root / "port"
            source.write_text("""
use std::time::{SystemTime as Clock, UNIX_EPOCH as START};
pub fn after() -> bool { Clock::now().duration_since(START).is_ok() }
""")
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["translated"], 1)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)

    def test_clock(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "clock.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            for f in report["functions"]:
                if f["name"] in {"other_epoch", "effect_epoch", "indirect", "capture"}:
                    self.assertTrue(f["todo"], f)
                else:
                    self.assertIsNone(f["todo"], f)
                    self.assertEqual(f["needs"], [] if f["name"] == "read" else ["BaClock"])
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE.replace("SystemTime::now()", "injected()") + ORACLE)
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                            "-o", exe], check=True)
            rows = subprocess.check_output([exe], text=True).splitlines()
            tests = ["namespace baport"]
            for i, row in enumerate(rows):
                sign, secs, nanos, *results = row.split()
                duration = f"BaDuration {{ secs: {secs}u64, nanos: {nanos}u32 }}"
                if sign == "wide":
                    expected = ", ".join(map(wide, results))
                    tests.append(f'test "duration {i}" {{ assert read({duration}) == ({expected}) }}')
                    continue
                payload = duration if sign == "Ok" else f"BaDurationError {{ magnitude: {duration} }}"
                ms, us, signed, ns, value, count = results
                tests.append(f'''
layer Sample{i}: BaClock {{
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {{ .{sign}({payload}) }}
}}
test "epoch {i}" {{
    provide {{ Sample{i} }} {{
        assert elapsed() == {ms}i64
        assert micros() == {us}i64
        assert signed() == {signed}i64
        assert generic<u8>(77i64, 3u8) == {ns}i64
        assert generic__u8(77i64, 3u8) == {ns}i64
        assert wrapper() == {ns}i64
        assert eager() == ({value}i64, {count}i64)
    }}
}}''')
            (port / "clock_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            out = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                           root / "test"], cwd=port, env=env, text=True)
            self.assertIn(f"executed={len(rows)} passed={len(rows)} failed=0 skipped=0 refused=0", out)
