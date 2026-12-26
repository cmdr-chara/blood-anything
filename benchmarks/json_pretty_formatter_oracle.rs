use serde_json::ser::{Formatter, PrettyFormatter};
use std::io::{self, Write};

struct Sink { bytes: Vec<u8>, calls: usize, fail_at: usize }
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { self.write_all(buf).map(|_| buf.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.calls += 1;
        if self.calls == self.fail_at { return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stop")); }
        self.bytes.extend_from_slice(buf);
        Ok(())
    }
}
fn sink(fail_at: usize) -> Sink { Sink { bytes: vec![], calls: 0, fail_at } }
fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
fn state(f: &PrettyFormatter) -> String { format!("{f:?}") }
fn main() {
    let mut fmt = PrettyFormatter::new();
    let mut w = sink(0);
    fmt.begin_array(&mut w).unwrap();
    fmt.begin_array_value(&mut w, true).unwrap();
    fmt.end_array_value(&mut w).unwrap();
    fmt.end_array(&mut w).unwrap();
    println!("seq {} {} {}", hex(&w.bytes), w.calls, state(&fmt));

    let mut fmt = PrettyFormatter::new();
    let mut w = sink(1);
    assert!(fmt.begin_array(&mut w).is_err());
    println!("begin_array_fail {} {} {}", hex(&w.bytes), w.calls, state(&fmt));

    for fail in 1..=3 {
        let mut fmt = PrettyFormatter::new();
        fmt.begin_array(&mut sink(0)).unwrap();
        fmt.begin_array(&mut sink(0)).unwrap();
        fmt.end_array_value(&mut sink(0)).unwrap();
        let mut w = sink(fail);
        assert!(fmt.end_array(&mut w).is_err());
        println!("end_array_fail{fail} {} {} {}", hex(&w.bytes), w.calls, state(&fmt));
    }

    for fail in 1..=2 {
        let mut fmt = PrettyFormatter::new();
        fmt.begin_array(&mut sink(0)).unwrap();
        let mut w = sink(fail);
        assert!(fmt.begin_array_value(&mut w, false).is_err());
        println!("begin_value_fail{fail} {} {} {}", hex(&w.bytes), w.calls, state(&fmt));
    }

    let mut fmt = PrettyFormatter::new();
    let mut w = sink(1);
    assert!(fmt.begin_object(&mut w).is_err());
    println!("begin_object_fail {} {} {}", hex(&w.bytes), w.calls, state(&fmt));
    let mut fmt = PrettyFormatter::new();
    let mut w = sink(1);
    assert!(fmt.begin_object_value(&mut w).is_err());
    println!("object_value_fail {} {} {}", hex(&w.bytes), w.calls, state(&fmt));
}
