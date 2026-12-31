use std::cell::RefCell;

#[link(name = "boxed_stream", kind = "static")]
unsafe extern "C" {
    fn run_stream(ticket: u64, prefix: u64) -> u64;
    fn blood_last_trap_code() -> i32;
}

#[derive(Debug, PartialEq)]
enum Event {
    Poll(usize),
    Drop,
    Observe(i64),
}

thread_local! {
    static LOG: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static LIVE: RefCell<Option<Box<dyn Iterator<Item = Outcome>>>> = const { RefCell::new(None) };
}

fn record(event: Event) {
    LOG.with_borrow_mut(|log| log.push(event));
}

struct Input<'a> {
    script: &'a [i64],
    at: usize,
}

impl Drop for Input<'_> {
    fn drop(&mut self) {
        record(Event::Drop);
    }
}

impl Iterator for Input<'_> {
    type Item = Outcome;
    fn next(&mut self) -> Option<Outcome> {
        record(Event::Poll(self.at));
        let code = self.script.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        match code {
            -1000 => panic!("poll failed"),
            0 => None,
            n if n < 0 => Some(Err(Failure {
                code: n.unsigned_abs(),
            })),
            n => Some(Ok(Packet {
                id: n as u64,
                bytes: vec![n as u8, n as u8 + 1],
            })),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        panic!("the wrapper uses its own default size hint")
    }
}

fn encode(item: Option<Outcome>) -> i64 {
    match item {
        Some(Ok(p)) => {
            assert_eq!(p.bytes, [p.id as u8, p.id as u8 + 1]);
            p.id as i64
        }
        Some(Err(e)) => -(e.code as i64),
        None => 0,
    }
}

const TICKET: u64 = 317;
#[unsafe(no_mangle)]
extern "C" fn step(ticket: u64) -> i64 {
    assert_eq!(ticket, TICKET);
    std::panic::catch_unwind(|| LIVE.with_borrow_mut(|slot| encode(slot.as_mut().unwrap().next())))
        .unwrap_or(-1000)
}
#[unsafe(no_mangle)]
extern "C" fn close_box(ticket: u64) {
    assert_eq!(ticket, TICKET);
    LIVE.with_borrow_mut(|slot| drop(slot.take().unwrap()));
}
#[unsafe(no_mangle)]
extern "C" fn observe(code: i64) {
    record(Event::Observe(code));
}

fn reference(script: &[i64], prefix: u64) -> u64 {
    let mut stream = Stream::from_box(Box::new(Input { script, at: 0 }));
    for _ in 0..prefix {
        observe(encode(stream.next()));
    }
    match stream.drain() {
        Err(err) => {
            observe(encode(Some(Err(err))));
            0
        }
        Ok(values) => {
            let count = values.len();
            for p in values {
                observe(encode(Some(Ok(p))));
            }
            count as u64 + 1
        }
    }
}

fn main() {
    // Includes non-fused input, recovery after an explicit error and an
    // error following a successful prefix that must be discarded.
    let scripts: &[&'static [i64]] = &[
        &[],
        &[4],
        &[8, 2, 5],
        &[0, 7, 9],
        &[-5, 6, 8],
        &[2, -3, 5, -9, 8],
        &[8, 11, 0, -4, 3],
        &[1, 7, 19, -31, -42, 3],
        &[5, -1000, 7],
        &[-4, -1000, 7],
    ];
    for &script in scripts {
        for prefix in 0..=4 {
            let expected = std::panic::catch_unwind(|| reference(script, prefix)).ok();
            let trace = LOG.take();
            LIVE.set(Some(Box::new(Input { script, at: 0 })));
            let value = unsafe { run_stream(TICKET, prefix) };
            let trapped = unsafe { blood_last_trap_code() } != 0;
            assert_eq!(
                (!trapped).then_some(value),
                expected,
                "{script:?}, prefix {prefix}"
            );
            // Only a panic during the borrowed next leaves the owner
            // with the calling frame. Model its drop on stack unwind.
            if trapped && script.iter().take(prefix as usize).any(|&v| v == -1000) {
                drop(LIVE.take().unwrap());
            }
            assert!(LIVE.take().is_none());
            assert_eq!(LOG.take(), trace, "{script:?}, prefix {prefix}");
        }
    }
}
