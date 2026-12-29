// Appended to the mutable take fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn extract(token: u64, mode: i32);
}

enum Ticket {
    One(Handle),
    Many(Vec<Handle>),
    Wrapped(Wrap),
}

#[derive(Debug, PartialEq)]
struct Observation {
    empty: [bool; 4],
    events: Vec<i32>,
    counts: Vec<usize>,
    first: Vec<u8>,
    other: Vec<u8>,
}

struct Probe {
    bin: Bin,
    buffer: *const Handle,
    pending: [Option<Ticket>; 4],
    events: Vec<i32>,
    counts: Vec<usize>,
}

impl Probe {
    fn release(&mut self, op: i32, ticket: Ticket) {
        self.events.push(10 + op);
        let handle = match &ticket {
            Ticket::One(handle) => handle,
            Ticket::Many(handles) => {
                assert_eq!(handles.as_ptr(), self.buffer);
                assert_eq!(handles.len(), 2);
                &handles[0]
            }
            Ticket::Wrapped(wrapper) => &wrapper.0,
        };
        self.counts.push(Rc::strong_count(handle));
        if let Ok(mut bytes) = handle.try_borrow_mut() {
            bytes.push(op as u8);
        }
        drop(ticket);
    }

    fn rust(&mut self, mode: i32) {
        let bin = &mut self.bin;
        let mut tickets = Vec::new();
        match mode {
            0..=3 => {
                let owner = match mode {
                    0 | 1 => take(bin, 42u16),
                    2 => inner(bin),
                    _ => outer(bin),
                };
                tickets.push((0, owner.map(Ticket::One)));
            }
            4 | 8 => {
                let (b, a) = both(bin);
                tickets.push((1, b.map(Ticket::One)));
                tickets.push((0, a.map(Ticket::One)));
            }
            5 => {
                let (x, y) = twice(bin);
                tickets.push((0, x.map(Ticket::One)));
                tickets.push((0, y.map(Ticket::One)));
            }
            6 => {
                let (vec, b) = mix(bin);
                tickets.push((2, Some(Ticket::Many(vec))));
                tickets.push((1, b.map(Ticket::One)));
            }
            7 | 9 => tickets.push((3, wrapped(bin).map(Ticket::Wrapped))),
            _ => unreachable!(),
        }
        self.events.extend(tickets.iter().map(|v| v.0));
        assert!(mode < 8, "caller fault");
        for (op, owner) in tickets {
            if let Some(value) = owner {
                self.release(op, value);
            }
        }
    }
}

// Each token is valid only for the synchronous call to extract. A repeated
// take sees None even if the first returned ticket is still held.
#[unsafe(no_mangle)]
extern "C" fn take_field(token: u64, op: i32) -> u64 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    probe.events.push(op);
    let bin = &mut probe.bin;
    let ticket = match op {
        0 => bin.a.take().map(Ticket::One),
        1 => bin.b.take().map(Ticket::One),
        2 => Some(Ticket::Many(std::mem::take(&mut bin.v))),
        3 => bin.w.take().map(Ticket::Wrapped),
        _ => unreachable!(),
    };
    if let Some(value) = ticket {
        assert!(probe.pending[op as usize].replace(value).is_none());
        token
    } else {
        0
    }
}

#[unsafe(no_mangle)]
extern "C" fn release_field(token: u64, op: i32) -> i32 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    let ticket = probe.pending[op as usize].take().unwrap();
    i32::from(catch_unwind(AssertUnwindSafe(|| probe.release(op, ticket))).is_err())
}

fn exercise(port: bool, mode: i32, variant: usize, held: bool) -> (bool, Observation) {
    let first = Rc::new(RefCell::new(vec![255, 0]));
    let other = Rc::new(RefCell::new(vec![77]));
    let bin = Bin {
        a: (variant != 0).then(|| first.clone()),
        b: match variant {
            1 => None,
            2 => Some(first.clone()),
            _ => Some(other.clone()),
        },
        v: vec![first.clone(), other.clone()],
        w: Some(Wrap(first.clone())),
        ready: vec![1],
        id: 8,
    };
    let mut probe = Probe {
        buffer: bin.v.as_ptr(),
        bin,
        pending: [const { None }; 4],
        events: vec![],
        counts: vec![],
    };
    let guard = held.then(|| first.borrow_mut());
    let panicked = if port {
        unsafe { extract(&raw mut probe as u64, mode) };
        let trapped = unsafe { blood_last_trap_code() } != 0;
        if trapped {
            // A trapped call leaves its unreleased owners with the host.
            for op in probe.events.iter().copied().filter(|&op| op < 4) {
                drop(probe.pending[op as usize].take());
            }
        }
        assert!(probe.pending.iter().all(Option::is_none));
        trapped
    } else {
        catch_unwind(AssertUnwindSafe(|| probe.rust(mode))).is_err()
    };
    drop(guard);
    let Bin { a, b, v, w, id, .. } = probe.bin;
    assert_eq!(id, 8);
    let empty = [a.is_none(), b.is_none(), v.is_empty(), w.is_none()];
    drop((a, b, v, w));
    assert_eq!((Rc::strong_count(&first), Rc::strong_count(&other)), (1, 1));
    (
        panicked,
        Observation {
            empty,
            events: probe.events,
            counts: probe.counts,
            first: first.take(),
            other: other.take(),
        },
    )
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..10 {
        for variant in 0..4 {
            for held in [false, true] {
                // A second panic during Rust unwind would abort the process.
                if held && mode == 9 {
                    continue;
                }
                assert_eq!(
                    exercise(false, mode, variant, held),
                    exercise(true, mode, variant, held),
                    "mode={mode}, variant={variant}, held={held}"
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}
