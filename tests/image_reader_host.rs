// Built next to the pinned GenericReader definition.
use std::io::{Cursor, ErrorKind, SeekFrom};

#[link(name = "reader", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn run_reader(token: u64, operation: u8, offset: i64) -> i64;
}

struct Probe {
    reader: GenericReader<'static>,
    borrowed: bool,
    calls: usize,
    bytes: Vec<u8>,
}

#[unsafe(no_mangle)]
extern "C" fn project_reader(token: u64) -> u64 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    assert!(!probe.borrowed);
    probe.borrowed = true;
    token
}

// Run the same operation on the wrapper (oracle) or the reborrowed field.
// The buffer starts nonempty so that overwrites and appends are observable.
fn apply(reader: &mut (impl BufRead + Seek), op: u8, n: i64) -> (i64, Vec<u8>) {
    let mut buf = vec![42; 3];
    let mut text = String::from("***");
    let result = match op {
        0 => reader.read(&mut buf).map(|n| n as u64),
        1 => reader.read_exact(&mut buf).map(|_| 0),
        2 => reader.read_to_end(&mut buf).map(|n| n as u64),
        3 => reader.read_until(n as u8, &mut buf).map(|n| n as u64),
        4 => reader.read_line(&mut text).map(|n| n as u64),
        5 => reader.read_to_string(&mut text).map(|n| n as u64),
        6 => reader.seek(SeekFrom::Start(n as u64)),
        7 => reader.seek(SeekFrom::Current(n)),
        8 => reader.seek(SeekFrom::End(n)),
        9 => reader.seek_relative(n).map(|_| 0),
        10 => reader.stream_position(),
        11 => reader.rewind().map(|_| 0),
        _ => unreachable!(),
    };
    let status = match result {
        Ok(n) => n as i64,
        Err(e) => match e.kind() {
            ErrorKind::UnexpectedEof => -1,
            ErrorKind::InvalidInput => -2,
            ErrorKind::InvalidData => -3,
            _ => panic!("{e}"),
        },
    };
    (
        status,
        match op {
            0..=3 => buf,
            4..=5 => text.into_bytes(),
            _ => vec![],
        },
    )
}

#[unsafe(no_mangle)]
extern "C" fn invoke_reader(token: u64, op: u8, offset: i64) -> i64 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    assert!(probe.borrowed);
    probe.borrowed = false;
    probe.calls += 1;
    let (status, bytes) = apply(&mut probe.reader.0, op, offset);
    probe.bytes = bytes;
    status
}

#[unsafe(no_mangle)]
extern "C" fn read_output(token: u64, index: u64) -> u64 {
    let probe = unsafe { &*(token as *const Probe) };
    probe.bytes.get(index as usize).map_or(256, |b| *b as u64)
}

#[unsafe(no_mangle)]
extern "C" fn check_output(token: u64, data: *const u8, len: usize) {
    let probe = unsafe { &*(token as *const Probe) };
    assert_eq!(probe.bytes, unsafe {
        std::slice::from_raw_parts(data, len)
    });
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    let operations = [
        (0, 0),
        (10, 0),
        (9, -1),
        (1, 0),
        (11, 0),
        (3, 10),
        (3, 33),
        (6, 1),
        (2, 0),
        (8, -2),
        (1, 0),
        (7, -99),
        (10, 0),
        (11, 0),
        (4, 0),
        (5, 0),
        (6, 0),
        (5, 0),
        (9, -99),
        (0, 0),
        (7, 5),
    ];
    for input in [
        b"abc\nx!z".as_slice(),
        b"",
        b"ab",
        b"\xff\na",
        "é!\nβ".as_bytes(),
    ] {
        let make = || GenericReader::new(Cursor::new(input));
        let mut expected = make();
        let mut probe = Probe {
            reader: make(),
            borrowed: false,
            calls: 0,
            bytes: vec![],
        };
        for (i, (op, offset)) in operations.into_iter().enumerate() {
            let (status, bytes) = apply(&mut expected, op, offset);
            let actual = unsafe { run_reader(&raw mut probe as u64, op, offset) };
            assert_eq!(unsafe { blood_last_trap_code() }, 0, "op {op}");
            assert_eq!(actual, status);
            assert_eq!(probe.bytes, bytes);
            assert_eq!(probe.calls, i + 1);
            assert!(!probe.borrowed);
            assert_eq!(
                probe.reader.stream_position().unwrap(),
                expected.stream_position().unwrap()
            );
        }
    }
    unsafe { blood_thread_leave() };
}
