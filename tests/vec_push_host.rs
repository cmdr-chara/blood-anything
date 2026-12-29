// Linked with the Blood translation of test_owned_vector_transfer.
use std::panic::{AssertUnwindSafe, catch_unwind};
#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn deposit(token: u64, ticket: u64, mode: i32, fail: i32) -> i32;
}

enum Transfer {
    Entry(Item),
    Hidden(Rc<dyn Any>),
}

#[unsafe(no_mangle)]
extern "C" fn store_item(token: u64, ticket: u64, slot: i32) -> i32 {
    // Both pointers refer to disjoint live stack slots in exercise.
    let sink = unsafe { &mut *(token as *mut Sink) };
    let pending = unsafe { &mut *(ticket as *mut Option<Transfer>) };
    let value = pending.take().unwrap();
    i32::from(
        catch_unwind(AssertUnwindSafe(|| match (slot, value) {
            (0, Transfer::Entry(item)) => sink.slots.entries.push(item),
            (1, Transfer::Entry(item)) => sink.slots.other.push(item),
            (2, Transfer::Entry(item)) => sink.slots.wrapped.push(Wrapped { item }),
            (3, Transfer::Hidden(item)) => sink.slots.hidden.push(item),
            _ => unreachable!(),
        }))
        .is_ok(),
    )
}

#[derive(Debug, PartialEq)]
struct Trace {
    bytes: Vec<Vec<u8>>,
    capacity: Vec<usize>,
    dropped: Vec<u8>,
    panicked: bool,
}
fn exercise(port: bool, mode: i32, reserved: usize, panic_at: u8) -> Trace {
    let mut sink = Sink {
        marker: 8,
        slots: Slots {
            entries: Vec::with_capacity(reserved),
            other: Vec::with_capacity(reserved),
            wrapped: Vec::with_capacity(reserved),
            hidden: Vec::with_capacity(reserved),
        },
    };
    let log = Rc::new(RefCell::new(Vec::new()));
    let guard = log.borrow_mut();
    let mut bytes = Vec::new();
    let mut capacity = Vec::new();
    for id in 1..=10u8 {
        let item = Item {
            id,
            log: log.clone(),
            data: vec![id, 0, 255],
            fail: id == panic_at,
        };
        let buffer = item.data.as_ptr();
        let value = if mode == 6 {
            Transfer::Hidden(Rc::new(item))
        } else {
            Transfer::Entry(item)
        };
        let address = match &value {
            Transfer::Hidden(rc) => Some(Rc::as_ptr(rc)),
            _ => None,
        };
        let fail = id == 6;
        if port {
            let mut pending = Some(value);
            let outcome = unsafe {
                deposit(
                    &raw mut sink as u64,
                    &raw mut pending as u64,
                    mode,
                    i32::from(fail),
                )
            };
            assert!(pending.is_none());
            assert_eq!(unsafe { blood_last_trap_code() } != 0, fail);
            if !fail {
                assert_eq!(outcome, 19);
            }
        } else {
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                match (mode, value) {
                    (0 | 1, Transfer::Entry(v)) => put(&mut sink, v, 7u8),
                    (2, Transfer::Entry(v)) => inner(&mut sink, v),
                    (3, Transfer::Entry(v)) => outer(&mut sink, v),
                    (4, Transfer::Entry(v)) => second(&mut sink, v),
                    (5, Transfer::Entry(v)) => wrap(&mut sink, v),
                    (6, Transfer::Hidden(v)) => hidden(&mut sink, v),
                    _ => unreachable!(),
                }
                assert!(!fail);
            }));
            assert_eq!(outcome.is_err(), fail);
        }
        assert_eq!(sink.marker, 8);
        let s = &sink.slots;
        let (last, cap) = match mode {
            0..=3 => (s.entries.last().unwrap(), s.entries.capacity()),
            4 => (s.other.last().unwrap(), s.other.capacity()),
            5 => (&s.wrapped.last().unwrap().item, s.wrapped.capacity()),
            _ => {
                let v = s.hidden.last().unwrap();
                assert_eq!(Rc::strong_count(v), 1);
                assert!(std::ptr::eq(address.unwrap(), Rc::as_ptr(v)));
                (v.downcast_ref::<Item>().unwrap(), s.hidden.capacity())
            }
        };
        assert_eq!(last.data.as_ptr(), buffer);
        assert!(Rc::ptr_eq(&last.log, &log));
        assert_eq!(Rc::strong_count(&log), 1 + usize::from(id));
        assert!(guard.is_empty());
        bytes.push(last.data.clone());
        capacity.push(cap);
    }
    drop(guard);
    let panicked = catch_unwind(AssertUnwindSafe(|| drop(sink))).is_err();
    let dropped = Rc::try_unwrap(log).unwrap().into_inner();
    assert_eq!(dropped, (1..=10).collect::<Vec<_>>());
    assert_eq!(panicked, panic_at != 0);
    Trace {
        bytes,
        capacity,
        dropped,
        panicked,
    }
}
fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for mode in 0..7 {
        for reserved in [0, 16] {
            for panic_at in [0, 1, 5, 10] {
                assert_eq!(
                    exercise(true, mode, reserved, panic_at),
                    exercise(false, mode, reserved, panic_at)
                );
            }
        }
    }
    unsafe { blood_thread_leave() }
}
