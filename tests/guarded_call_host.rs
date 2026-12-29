// Appended to the Rust fixture in test_guarded_calls.
use std::cell::Ref;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn guarded(token: u64, mode: i32) -> i32;
}

enum Loan<'a> {
    Clear(RefMut<'a, Vec<Rc<Item>>>),
    Reset(RefMut<'a, State>),
    Copy(Ref<'a, Vec<Rc<Item>>>),
    Snapshot(Ref<'a, State>),
}

struct Probe<'a> {
    store: &'a Store,
    loan: Option<Loan<'a>>,
    op: i32,
    items: Option<Vec<Rc<Item>>>,
    pairs: Option<Vec<Pair>>,
}

// Only valid during the synchronous export. The loan borrows the store,
// which outlives the stack probe and both host callbacks.
#[unsafe(no_mangle)]
extern "C" fn acquire(token: u64, op: i32) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.op, -1);
    p.op = op;
    p.loan = match op {
        0 => p.store.events.try_borrow_mut().ok().map(Loan::Clear),
        1 => p.store.other.try_borrow_mut().ok().map(Loan::Clear),
        2 => p.store.state.try_borrow_mut().ok().map(Loan::Reset),
        3 => p.store.events.try_borrow().ok().map(Loan::Copy),
        4 => p.store.state.try_borrow().ok().map(Loan::Snapshot),
        _ => unreachable!(),
    };
    p.loan.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn consume(token: u64, op: i32) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.op, op);
    let loan = p.loan.take().unwrap();
    catch_unwind(AssertUnwindSafe(|| {
        match loan {
            Loan::Clear(mut g) => g.clear(),
            Loan::Reset(mut g) => g.queue.reset(),
            Loan::Copy(g) => p.items = Some(g.clone()),
            Loan::Snapshot(g) => p.pairs = Some(g.queue.snapshot()),
        }
        1 + op
    }))
    .unwrap_or(0)
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: Option<i32>,
    lengths: [usize; 3],
    drops: Vec<(u8, bool)>,
}

fn exercise(port: bool, alias: bool, mode: i32, case: u8) -> Outcome {
    let log = Log::default();
    let events = Events::default();
    let other = if alias {
        events.clone()
    } else {
        Events::default()
    };
    let make = |cell, id, fail| {
        Rc::new(Item {
            id,
            owner: Rc::downgrade(cell),
            log: log.clone(),
            fail,
        })
    };
    let n = if case == 0 { 0 } else { 4 };
    for id in 0..n {
        let fail = case == 4 && id == 1;
        events
            .borrow_mut()
            .push(make(&events, id, fail && (mode < 4 || mode == 4 && alias)));
        if !alias {
            other
                .borrow_mut()
                .push(make(&other, id + 8, fail && mode == 4));
        }
    }
    let shared = make(&events, 16, false);
    let pairs = vec![Pair(shared.clone(), shared.clone()); n as usize];
    let store = Store {
        events,
        other,
        state: RefCell::new(State {
            queue: Queue(pairs),
        }),
    };
    let read = (case == 1).then(|| store.events.borrow());
    let write = (case == 2).then(|| store.events.borrow_mut());
    let other = (case == 3).then(|| store.other.borrow_mut());
    let state_read = (case == 1).then(|| store.state.borrow());
    let state_write = (case == 2).then(|| store.state.borrow_mut());
    let mut probe = Probe {
        store: &store,
        loan: None,
        op: -1,
        items: None,
        pairs: None,
    };
    let result = if port {
        let value = unsafe { guarded(&raw mut probe as u64, mode) };
        assert!(probe.loan.is_none());
        assert_eq!(probe.op, (mode - 3).max(0));
        (unsafe { blood_last_trap_code() } == 0).then_some(value)
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            match mode {
                0 | 1 => purge(&store, 1u8),
                2 => clear(&store),
                3 => forward(&store),
                4 => alternate(&store),
                5 => reset(&store),
                6 => probe.items = Some(copies(&store)),
                7 => probe.pairs = Some(snapshot(&store)),
                _ => unreachable!(),
            }
            if mode >= 6 { mode - 2 } else { 1 }
        }))
        .ok()
    };
    drop((read, write, other, state_read, state_write));
    assert_eq!(probe.items.is_some(), result == Some(4));
    assert_eq!(probe.pairs.is_some(), result == Some(5));
    if let Some(mut values) = probe.items.take() {
        let original = store.events.borrow_mut();
        assert_eq!(values.len(), original.len());
        for (a, b) in values.iter().zip(original.iter()) {
            assert!(Rc::ptr_eq(a, b));
            assert_eq!(Rc::strong_count(a), 2);
        }
        values.clear();
        assert_eq!(original.len(), n as usize);
    }
    if let Some(pairs) = probe.pairs.take() {
        assert_eq!(pairs.len(), n as usize);
        assert_eq!(Rc::strong_count(&shared), 1 + 4 * pairs.len());
        for Pair(a, b) in pairs {
            assert!(Rc::ptr_eq(&a, &shared));
            assert!(Rc::ptr_eq(&b.downcast::<Item>().unwrap(), &a));
        }
    }
    // The two fields can alias. End each exclusive probe before the next.
    let events = store.events.borrow_mut().len();
    let other = store.other.borrow_mut().len();
    let lengths = [events, other, store.state.borrow_mut().queue.0.len()];
    let drops = log.take();
    assert!(drops.iter().all(|&(_, locked)| locked));
    if case == 4 && mode <= 4 {
        assert_eq!(result, None);
        assert_eq!(drops.len(), 4);
    }
    Outcome {
        result,
        lengths,
        drops,
    }
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for alias in [false, true] {
        for mode in 0..8 {
            for case in 0..6 {
                assert_eq!(
                    exercise(false, alias, mode, case),
                    exercise(true, alias, mode, case)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}
