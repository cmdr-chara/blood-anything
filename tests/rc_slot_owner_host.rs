// Appended to the shared Rc field fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn project(token: u64, mode: i32) -> i32;
}

enum Ticket<'a> {
    Slot(&'a Handle),
    Owner(Handle),
}

#[derive(Debug, PartialEq)]
struct Observation {
    slot: Option<usize>,
    aliases_first: bool,
    count: usize,
    updated: bool,
}

impl Ticket<'_> {
    fn inspect(&self, frame: &Frame) -> Observation {
        let handle = match self {
            Self::Slot(slot) => *slot,
            Self::Owner(owner) => owner,
        };
        let slot = match self {
            Self::Slot(_) => Some(
                [
                    Some(&frame.first),
                    frame.second.as_ref(),
                    Some(&frame.nested.data),
                ]
                .iter()
                .position(|value| value.is_some_and(|v| std::ptr::eq(v, handle)))
                .expect("the loan must refer to a physical field"),
            ),
            Self::Owner(_) => None,
        };
        let updated = handle
            .try_borrow_mut()
            .map(|mut bytes| bytes.push(0x80))
            .is_ok();
        Observation {
            slot,
            aliases_first: Rc::ptr_eq(handle, &frame.first),
            count: Rc::strong_count(handle),
            updated,
        }
    }
}

struct Probe<'a> {
    frame: &'a Frame,
    ticket: Option<Ticket<'a>>,
    result: Option<Observation>,
    calls: usize,
}

// The frame and probe live on the calling stack for the whole ABI call.
#[unsafe(no_mangle)]
extern "C" fn project_handle(token: u64, op: i32) -> u64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    p.calls += 1;
    let field = match op {
        0 | 1 => Some(&p.frame.first),
        2 | 3 => p.frame.second.as_ref(),
        4 | 5 => Some(&p.frame.nested.data),
        _ => unreachable!(),
    };
    p.ticket = field.map(|v| {
        if op % 2 == 0 {
            Ticket::Slot(v)
        } else {
            Ticket::Owner(v.clone())
        }
    });
    if p.ticket.is_some() { token } else { 0 }
}

#[unsafe(no_mangle)]
extern "C" fn release_handle(ticket: u64) {
    let p = unsafe { &mut *(ticket as *mut Probe) };
    p.result = Some(p.ticket.take().unwrap().inspect(p.frame));
}

fn run(frame: &Frame, mode: i32, blood: bool) -> Option<Option<Observation>> {
    if blood {
        let mut p = Probe {
            frame,
            ticket: None,
            result: None,
            calls: 0,
        };
        let status = unsafe { project(&raw mut p as u64, mode) };
        assert_eq!(p.calls, 1);
        if unsafe { blood_last_trap_code() } != 0 {
            // The trap boundary releases the ticket by dropping the probe.
            assert!(matches!(
                (mode, p.ticket.as_ref()),
                (12, Some(Ticket::Slot(_))) | (13, Some(Ticket::Owner(_)))
            ));
            return None;
        }
        assert!(p.ticket.is_none());
        assert_eq!(status, i32::from(p.result.is_some()));
        Some(p.result)
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            let value = match mode {
                0 | 1 => Some(Ticket::Slot(slot(frame, 3u8))),
                2 => Some(Ticket::Slot(inner(frame))),
                3 | 12 => Some(Ticket::Slot(outer(frame))),
                4 | 5 => Some(Ticket::Owner(get(frame, 5u16))),
                6 => Some(Ticket::Owner(indirect(frame))),
                7 | 13 => Some(Ticket::Owner(forwarded(frame))),
                8 => maybe(frame).map(Ticket::Slot),
                9 => clone_second(frame).map(Ticket::Owner),
                10 => Some(Ticket::Slot(nested_slot(frame))),
                11 => Some(Ticket::Owner(nested(frame))),
                _ => unreachable!(),
            };
            assert!(mode < 12, "caller fault");
            value.map(|v| v.inspect(frame))
        }))
        .ok()
    }
}

fn exercise(
    blood: bool,
    variant: usize,
    mode: i32,
    held: bool,
) -> (Option<Option<Observation>>, Vec<u8>, Vec<u8>) {
    let first = Rc::new(RefCell::new(vec![0, 255]));
    let other = Rc::new(RefCell::new(vec![42]));
    let frame = Frame {
        id: 7,
        first: first.clone(),
        second: match variant {
            0 => None,
            1 => Some(first.clone()),
            _ => Some(other.clone()),
        },
        nested: Rc::new(Nested {
            data: first.clone(),
        }),
    };
    let counts = || (Rc::strong_count(&first), Rc::strong_count(&other));
    let before = counts();
    let guard = held.then(|| first.borrow_mut());
    let result = run(&frame, mode, blood);
    assert_eq!(counts(), before);
    drop(guard);
    drop(frame);
    (result, first.take(), other.take())
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for variant in 0..3 {
        for mode in 0..14 {
            for held in [false, true] {
                assert_eq!(
                    exercise(false, variant, mode, held),
                    exercise(true, variant, mode, held)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}
