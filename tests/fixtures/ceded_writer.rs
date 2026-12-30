use std::io::{self, Write};

pub struct Pen<'a, W: Write> { out: &'a mut W, line: u32, wide: bool }
impl<'a, W: Write> Pen<'a, W> {
    pub fn new(out: &'a mut W, wide: bool) -> Pen<'a, W> { Pen { out, line: 0, wide } }
    pub fn put(&mut self, text: &[u8]) -> io::Result<u32> {
        self.line += 1;
        if self.wide { self.out.write_all(b"  ")?; }
        self.out.write_all(text)?;
        writeln!(self.out, " {}", self.line)?;
        Ok(self.line)
    }
    pub fn done(&mut self) -> io::Result<()> { self.out.flush() }
}
pub struct PenBuilder<'a, W: Write> { out: &'a mut W, wide: bool, extra: u32 }
impl<'a, W: Write> PenBuilder<'a, W> {
    pub fn new(out: &'a mut W) -> Self { PenBuilder { out, wide: false, extra: 0 } }
    pub fn wide(mut self, wide: bool) -> Self { self.wide = wide; self }
    pub fn build(self) -> Pen<'a, W> { Pen::new(self.out, self.wide) }
}

#[derive(Clone)]
pub struct Sink { pub bytes: Vec<u8>, pub room: usize, pub flushes: u32 }
impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = b.len().min(self.room).min(3);
        self.bytes.extend_from_slice(&b[..n]);
        self.room -= n;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { self.flushes += 1; Ok(()) }
}

pub fn last_use(room: usize, wide: bool) -> u32 {
    let mut sink = Sink { bytes: Vec::new(), room, flushes: 0 };
    let mut pen = PenBuilder::new(&mut sink).wide(wide).build();
    let mut n = 0;
    if let Ok(a) = pen.put(b"alpha") { n += a; }
    if let Ok(a) = pen.put(b"beta") { n += a; }
    n
}

// Every function below looks at the lent writer again.
pub fn read_back(room: usize) -> usize {
    let mut sink = Sink { bytes: Vec::new(), room, flushes: 0 };
    { let mut pen = Pen::new(&mut sink, true); let _ = pen.put(b"x"); }
    sink.bytes.len()
}
pub fn literal_read_back(room: usize) -> usize {
    let mut sink = Sink { bytes: Vec::new(), room, flushes: 0 };
    { let mut pen = Pen { out: &mut sink, line: 4, wide: false }; let _ = pen.put(b"x"); }
    sink.bytes.len()
}
pub fn callers_writer<W: Write>(out: &mut W) -> io::Result<u32> { let mut pen = Pen::new(out, false); pen.put(b"seen") }
pub fn literal_callers<W: Write>(out: &mut W) -> io::Result<u32> { let mut pen = Pen { out, line: 1, wide: false }; pen.put(b"seen") }
pub fn in_loop(times: u32) -> u32 {
    let mut sink = Sink { bytes: Vec::new(), room: 9, flushes: 0 };
    let mut n = 0;
    for _ in 0..times { let mut pen = Pen::new(&mut sink, false); if let Ok(a) = pen.put(b"abc") { n += a } }
    n
}
pub fn take_back<'a, W: Write>(pen: Pen<'a, W>) -> &'a mut W { pen.out }
pub fn swap_out<'a, W: Write>(pen: &mut Pen<'a, W>, other: &'a mut W) { pen.out = other; }
pub fn exchange<'a, W: Write>(a: &mut Pen<'a, W>, b: &mut Pen<'a, W>) { std::mem::swap(&mut a.out, &mut b.out) }
pub fn replaced<'a, W: Write>(pen: &mut Pen<'a, W>, other: &'a mut W) -> &'a mut W { std::mem::replace(&mut pen.out, other) }
pub fn maybe<'a, W: Write>(out: &'a mut W, yes: bool) -> Option<Pen<'a, W>> { if yes { Some(Pen::new(out, false)) } else { None } }
pub fn peek<'b, 'a, W: Write>(pen: &'b mut Pen<'a, W>) -> &'b mut W { &mut *pen.out }
pub fn choose<'a, W: Write>(a: &'a mut W, b: &'a mut W, first: bool) -> Pen<'a, W> { if first { Pen::new(a, false) } else { Pen::new(b, true) } }
pub fn prelude<'a, W: Write>(out: &'a mut W) -> io::Result<Pen<'a, W>> { out.write_all(b"head")?; Ok(Pen::new(out, true)) }

pub struct Noisy { pub n: u32 }
impl Write for Noisy {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { Ok(b.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
impl Drop for Noisy { fn drop(&mut self) { println!("dropped {}", self.n) } }
pub fn noisy(n: u32) -> u32 { let mut w = Noisy { n }; let mut pen = Pen::new(&mut w, false); if let Ok(a) = pen.put(b"q") { a } else { 0 } }
