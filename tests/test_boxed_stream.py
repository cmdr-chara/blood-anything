"""One live dynamic iterator, explicit polls, errors and destruction in order."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from native_ffi_host import run_host
from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
pub struct Packet { bytes: Vec<u8>, id: u64 }
pub struct Failure { code: u64 }
type Outcome = Result<Packet, Failure>;
pub struct Stream<'a> { input: Box<dyn Iterator<Item = Outcome> + 'a> }
impl<'a> Stream<'a> {
    pub fn from_box(input: Box<dyn Iterator<Item = Outcome> + 'a>) -> Self { Self { input } }
    pub fn drain(self) -> Result<Vec<Packet>, Failure> { self.collect() }
}
impl Iterator for Stream<'_> {
    type Item = Outcome;
    fn next(&mut self) -> Option<Outcome> { self.input.next() }
}
"""

REJECTED = """
type Input = Box<dyn Iterator<Item = Outcome>>;
fn effect(input: Input) -> Stream<'static> {
    Stream { input: { println!("created"); input } }
}
fn consume(mut input: Input) -> Stream<'static> {
    let _ = input.next();
    Stream { input }
}
fn erase_send(input: Box<dyn Iterator<Item = Outcome> + Send>) -> Stream<'static> {
    Stream { input }
}
struct Cleanup { input: Input }
impl Drop for Cleanup { fn drop(&mut self) { println!("cleanup"); } }
fn cleanup(input: Input) -> Cleanup { Cleanup { input } }
struct Extra { input: Input, flag: bool }
fn tagged(input: Input) -> Extra { Extra { input, flag: true } }
struct Borrowed<'a> { input: Box<dyn Iterator<Item = Result<&'a u8, u8>> + 'a> }
fn borrowed<'a>(input: Box<dyn Iterator<Item = Result<&'a u8, u8>> + 'a>) -> Borrowed<'a> {
    Borrowed { input }
}
struct Loud;
impl Drop for Loud { fn drop(&mut self) { println!("discarded"); } }
struct OwnsLoud { input: Box<dyn Iterator<Item = Result<Loud, u8>>> }
fn observable(input: Box<dyn Iterator<Item = Result<Loud, u8>>>) -> OwnsLoud {
    OwnsLoud { input }
}
struct Repeated { input: Input }
impl Iterator for Repeated {
    type Item = Outcome;
    fn next(&mut self) -> Option<Outcome> { self.input.next(); self.input.next() }
}
fn repeated(x: Repeated) -> Result<Vec<Packet>, Failure> { x.collect() }
struct Override { input: Input }
impl Iterator for Override {
    type Item = Outcome;
    fn next(&mut self) -> Option<Outcome> { self.input.next() }
    fn collect<B: FromIterator<Outcome>>(self) -> B { panic!() }
}
fn overridden(x: Override) -> Result<Vec<Packet>, Failure> { x.collect() }
struct Hint { input: Input }
impl Iterator for Hint {
    type Item = Outcome;
    fn next(&mut self) -> Option<Outcome> { self.input.next() }
    fn size_hint(&self) -> (usize, Option<usize>) { panic!() }
}
fn hinted(x: Hint) -> Result<Vec<Packet>, Failure> { x.collect() }
struct Other { input: Input }
impl Other { fn collect(self) -> Result<Vec<Packet>, Failure> { panic!() } }
fn inherent(x: Other) -> Result<Vec<Packet>, Failure> { x.collect() }
fn detached(x: Stream<'_>) -> Result<Vec<Packet>, Failure> { x.drain() }
"""

BRIDGE = """
namespace baport
extern service Host {
    fn step(ticket: u64) -> i64 = "step"
    fn close(ticket: u64) = "close_box"
    fn observe(code: i64) = "observe"
}
layer Dynamic: SERVICE needs { Host } {
    fn poll(ticket: u64) -> Option<Option<std.Result<Packet, Failure>>> {
        let n = Host.step(ticket)
        if n == -1000i64 { return .None }
        if n == 0i64 { return .Some(.None) }
        if n < 0i64 { return .Some(.Some(.Err(Failure { code: (-n).to_u64() }))) }
        let bytes: Vec<u8> = [n.to_u8(), n.to_u8() + 1u8]
        .Some(.Some(.Ok(Packet { id: n.to_u64(), bytes: move bytes })))
    }
    fn release(move cursor: BOX) {
        let BOX { ticket: ticket } = move cursor
        Host.close(ticket)
    }
}
fn check_packet(packet: Packet) -> i64 {
    assert packet.bytes.len() == 2u64
    assert packet.bytes[0] == packet.id.to_u8()
    assert packet.bytes[1] == packet.id.to_u8() + 1u8
    packet.id.to_i64()
}
@export("run_stream")
pub fn run_stream(ticket: u64, prefix: u64) -> u64 {
    provide { Host } {
        provide { Dynamic } {
            let stream = NEW(move BOX { ticket: ticket })
            for i in 0u64..prefix {
                let code = match move NEXT(mut stream) {
                    .Some(.Ok(packet)) => check_packet(packet),
                    .Some(.Err(err)) => -err.code.to_i64(),
                    .None => 0i64,
                }
                Host.observe(code)
            }
            match move DRAIN(move stream) {
                .Err(err) => { Host.observe(-err.code.to_i64()); 0u64 },
                .Ok(values) => {
                    for index in 0u64..values.len() { Host.observe(check_packet(values[index])) }
                    values.len() + 1u64
                },
            }
        }
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BoxedStream(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        source = self.root / "stream.rs"
        source.write_text(code)
        self.port = self.root / "port"
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())["functions"]

    def test_live_cursor(self):
        rows = self.translate(SOURCE)
        self.assertEqual(len(rows), 3)
        for row in rows:
            self.assertIsNone(row["todo"], row)
        new, drain, poll = rows
        self.assertEqual(new["needs"], [])
        self.assertEqual(drain["needs"], poll["needs"])
        self.assertEqual(poll["mut_params"], [0])
        service, = poll["needs"]
        bridge = BRIDGE.replace("SERVICE", service).replace("BOX", service.removesuffix("Host") + "Box")
        bridge = bridge.replace("NEW", new["name"]).replace("NEXT", poll["name"]).replace("DRAIN", drain["name"])
        (self.port / "bridge.blood").write_text(bridge)
        package = self.port / "package.blood"
        package.write_text(package.read_text().replace(
            "\n}", '\n    ffi: Ffi { symbols: ["run_stream", "step", "observe", "close_box"] }\n}'))
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + Path(__file__).with_name("boxed_stream_host.rs").read_text())
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        run_host(self.port, self.root, "boxed_stream", oracle,
                 ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-L", self.root, "-o", binary],
                 binary, self.root / "ffi.db")

    def test_reject_unproven_delegation(self):
        rows = {r["name"]: r for r in self.translate(SOURCE + REJECTED)}
        for name in ("effect", "consume", "erase_send", "cleanup", "tagged", "borrowed", "observable",
                     "Repeated_next", "repeated", "overridden", "hinted", "inherent", "detached"):
            self.assertTrue(rows[name]["todo"], name)
        self.assertIsNone(rows["Override_next"]["todo"])
