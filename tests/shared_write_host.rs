// Appended to test_shared_write's Rust source.
use std::cell::RefMut;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn shared_write(token: u64, mode: i32);
}

type Item = Option<Rc<Value>>;
enum Pending<'a> {
    Item(RefMut<'a, Item>, Item),
    Flag(RefMut<'a, bool>, bool),
    Gear(RefMut<'a, Gear>, Gear),
}
struct Probe<'a> {
    store: &'a Store,
    incoming: Option<Item>,
    pending: Option<Pending<'a>>,
}

// One synchronous export owns the stack probe until the guard is consumed.
// Move the value inside catch_unwind so a conflict drops it during unwind.
#[unsafe(no_mangle)]
extern "C" fn start_write(token: u64, op: i32, ticket: u64) -> i32 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    let s = probe.store;
    assert!(probe.pending.is_none());
    let acquired = catch_unwind(AssertUnwindSafe(|| {
        if op < 3 {
            assert_eq!(ticket, 73);
            let item = probe.incoming.take().unwrap();
            let value = if op == 1 { Some(item.unwrap()) } else { item };
            let slot = match op {
                0 => RefMut::map(s.first.borrow_mut(), |state| &mut state.value),
                1 => RefMut::map(s.second.borrow_mut(), |state| &mut state.value),
                _ => s.cached.borrow_mut(),
            };
            Pending::Item(slot, value)
        } else if op == 5 {
            let gear = if ticket == 0 {
                Gear::Reverse
            } else {
                Gear::Forward
            };
            Pending::Gear(RefMut::map(s.first.borrow_mut(), |s| &mut s.gear), gear)
        } else {
            let cell = if op == 3 { &s.first } else { &s.second };
            Pending::Flag(
                RefMut::map(cell.borrow_mut(), |s| &mut s.ready),
                ticket != 0,
            )
        }
    }));
    probe.pending = acquired.ok();
    i32::from(probe.pending.is_some())
}

#[unsafe(no_mangle)]
extern "C" fn finish_write(token: u64) -> i32 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    let lease = probe.pending.take().unwrap();
    let result = catch_unwind(AssertUnwindSafe(move || match lease {
        Pending::Item(mut slot, value) => *slot = value,
        Pending::Flag(mut slot, flag) => *slot = flag,
        Pending::Gear(mut slot, gear) => *slot = gear,
    }));
    i32::from(result.is_ok())
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    trapped: bool,
    values: [Option<u8>; 3],
    flags: [bool; 2],
    gears: [Gear; 2],
    drops: Vec<(u8, bool, bool)>,
}
fn exercise(port: bool, alias: bool, mode: i32, case: i32) -> Snapshot {
    let trace = Events::default();
    let writes_item = matches!(mode, 0..=5 | 9..=11);
    let cell = || {
        Rc::new(RefCell::new(State {
            value: None,
            ready: mode == 8,
            gear: if mode == 12 {
                Gear::Forward
            } else {
                Gear::Reverse
            },
        }))
    };
    let first = cell();
    let second = if alias { first.clone() } else { cell() };
    let store = Store {
        first,
        second,
        cached: RefCell::default(),
    };
    let target = if mode == 4 {
        &store.second
    } else {
        &store.first
    };
    let make = |id| {
        Rc::new(Value {
            id,
            trace: trace.clone(),
            cell: Rc::downgrade(target),
            fail: id == 1 && case == 3 && writes_item,
        })
    };
    if mode == 5 {
        *store.cached.borrow_mut() = Some(make(1))
    } else {
        target.borrow_mut().value = Some(make(1))
    }
    let item = if !writes_item || (case == 4 && mode != 4) {
        None
    } else if case == 5 && mode != 5 {
        target.borrow().value.clone()
    } else {
        Some(make(255))
    };
    let identity = item.as_ref().map(Rc::downgrade);
    let reader = (case == 1).then(|| store.first.borrow());
    let writer = (case == 2).then(|| store.second.borrow_mut());
    let cached = (case == 2).then(|| store.cached.borrow());
    let trapped = if port {
        let mut probe = Probe {
            store: &store,
            incoming: writes_item.then_some(item),
            pending: None,
        };
        unsafe { shared_write(&raw mut probe as u64, mode) };
        assert!(probe.pending.is_none() && probe.incoming.is_none());
        unsafe { blood_last_trap_code() != 0 }
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => tagged(&store, item, 9u8),
            2 => middle(&store, item),
            3 => outer(&store, item),
            4 => replace(&store, item.unwrap()),
            5 => replace_all(&store, item),
            6 => mark(&store),
            9 => store.put(item),
            10 => store.relay(item),
            11 => store.again(item),
            12 => store.shift(Gear::Reverse),
            13 => store.shift(Gear::Forward),
            _ => flag(&store, mode == 7),
        }))
        .is_err()
    };
    drop((reader, writer, cached));
    let inspect = |v: &Item| v.as_ref().map(|v| v.id);
    let first = store.first.borrow_mut();
    let second = if alias {
        None
    } else {
        Some(store.second.borrow_mut())
    };
    let second = second.as_deref().unwrap_or(&first);
    let cached = store.cached.borrow_mut();
    let result = match mode {
        4 => &second.value,
        5 => &*cached,
        _ => &first.value,
    };
    if let Some(weak) = identity {
        if let Some(value) = weak.upgrade() {
            assert!(Rc::ptr_eq(result.as_ref().unwrap(), &value));
            assert_eq!(Rc::strong_count(&value), 2);
        } else {
            assert!(trapped)
        }
    }
    Snapshot {
        trapped,
        values: [
            inspect(&first.value),
            inspect(&second.value),
            inspect(&cached),
        ],
        flags: [first.ready, second.ready],
        gears: [first.gear, second.gear],
        drops: trace.borrow().clone(),
    }
}
fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for mode in 0..14 {
        for case in 0..6 {
            for alias in [false, true] {
                assert_eq!(
                    exercise(false, alias, mode, case),
                    exercise(true, alias, mode, case),
                    "mode {mode}, case {case}, alias {alias}"
                );
            }
        }
    }
    unsafe { blood_thread_leave() }
}
