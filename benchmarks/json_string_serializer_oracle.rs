use serde_core::ser::Serializer;
use std::io::{self, Write};

struct Sink { bytes: Vec<u8>, calls: usize, fail_at: usize }
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls == self.fail_at { return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stop")); }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect::<String>() }
fn main() {
    let input = "a\"b\\c\n\t\u{8}\u{c}\r\u{1f}α😀/";
    let mut ser = serde_json::Serializer::new(Vec::<u8>::new());
    ser.serialize_str(input).unwrap();
    println!("compact {}", hex(&ser.into_inner()));
    let mut ser = serde_json::Serializer::new(Vec::<u8>::new());
    ser.serialize_unit_variant("E", 0, "x\ny").unwrap();
    println!("variant {}", hex(&ser.into_inner()));
    let sink = Sink { bytes: vec![], calls: 0, fail_at: 3 };
    let mut ser = serde_json::Serializer::new(sink);
    let err = ser.serialize_str("ab\ncd").unwrap_err();
    let sink = ser.into_inner();
    println!("failure {} {} {}", hex(&sink.bytes), sink.calls, err);

    for (name, value) in [("char_a", 'a'), ("char_emoji", '😀'), ("char_newline", '\n')] {
        let mut ser = serde_json::Serializer::new(Vec::<u8>::new());
        ser.serialize_char(value).unwrap();
        println!("{} {}", name, hex(&ser.into_inner()));
    }
    for fail_at in 1..=3 {
        let sink = Sink { bytes: vec![], calls: 0, fail_at };
        let mut ser = serde_json::Serializer::new(sink);
        let err = ser.serialize_char('a').unwrap_err();
        let sink = ser.into_inner();
        println!("char_failure{} {} {} {}", fail_at, hex(&sink.bytes), sink.calls, err);
    }
}
