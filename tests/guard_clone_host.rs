// Appended to the Rust fixture in test_derived_guard_clone.
use std::cell::Ref;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn copy_entry(token: u64, mode: i32) -> i32;
}

struct Probe<'a> {
    store: &'a Store,
    loan: Option<Ref<'a, Option<Entry>>>,
    value: Option<Entry>,
    phase: i32,
}

// Both callbacks are synchronous. The store outlives the loan and the probe.
#[unsafe(no_mangle)]
extern "C" fn lock_entry(token: u64) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.phase, 0);
    p.phase = 1;
    p.loan = p.store.item.try_borrow().ok();
    p.loan.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn duplicate(token: u64) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.phase, 1);
    p.phase = 2;
    let loan = p.loan.take().unwrap();
    match catch_unwind(AssertUnwindSafe(move || loan.clone())) {
        Ok(result) => {
            p.value = result;
            if p.value.is_some() { 42 } else { 0 }
        }
        Err(_) => -1,
    }
}

fn exercise(port: bool, mode: i32, case: u8) -> (Option<i32>, Vec<(u8, bool)>) {
    let log = Log::default();
    let name: Rc<str> = Rc::from("雪\0a");
    let store = Rc::new(Store {
        item: RefCell::default(),
    });
    let observer = |id| Observe {
        owner: Rc::downgrade(&store),
        log: log.clone(),
        id,
        fail: case == 4 && id == 2,
    };
    *store.item.borrow_mut() = match case {
        0 => None,
        1 => Some(Entry::Empty),
        _ => Some(Entry::Data(
            observer(1),
            name.clone(),
            vec![7, 0, 255],
            observer(2),
        )),
    };
    let write = (case == 3).then(|| store.item.borrow_mut());
    let read = (case == 5).then(|| store.item.borrow());
    let mut probe = Probe {
        store: &store,
        loan: None,
        value: None,
        phase: 0,
    };
    let result = if port {
        let id = unsafe { copy_entry(&raw mut probe as u64, mode) };
        assert_eq!(probe.phase, if case == 3 { 1 } else { 2 });
        assert!(probe.loan.is_none());
        (unsafe { blood_last_trap_code() } == 0).then_some(id)
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            probe.value = match mode {
                0 | 1 => snapshot(&store, 5u8),
                2 => forward(&store),
                _ => outer(&store),
            };
            if probe.value.is_some() { 42 } else { 0 }
        }))
        .ok()
    };
    drop((write, read));
    assert_eq!(result == Some(42), probe.value.is_some());
    if let Some(Entry::Data(_, text, bytes, _)) = &mut probe.value {
        assert!(Rc::ptr_eq(text, &name));
        assert_eq!(Rc::strong_count(&name), 3);
        bytes[0] = 6;
        let original = store.item.borrow_mut();
        let Some(Entry::Data(_, _, source, _)) = &*original else {
            unreachable!()
        };
        assert_eq!(source, &[7, 0, 255]);
    }
    let value = probe.value.take();
    let caller = catch_unwind(AssertUnwindSafe(move || {
        assert_ne!(case, 6);
        drop(value);
    }));
    assert_eq!(caller.is_err(), case == 6);
    assert_eq!(Rc::strong_count(&name), if case >= 2 { 2 } else { 1 });
    assert!(store.item.try_borrow_mut().is_ok());
    let events = log.take();
    match case {
        0 | 1 | 3 => assert!(events.is_empty()),
        4 => assert_eq!(events, [(11, true), (12, true), (21, true)]),
        _ => assert_eq!(events, [(11, true), (12, true), (21, false), (22, false)]),
    }
    (result, events)
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..4 {
        for case in 0..7 {
            assert_eq!(exercise(false, mode, case), exercise(true, mode, case));
        }
    }
    unsafe { blood_thread_leave() };
}
