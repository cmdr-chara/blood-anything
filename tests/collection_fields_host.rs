// Linked to the generated Blood program by test_collection_fields.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn query(token: u64, mode: i32, n: i32) -> i64;
}

struct Probe {
    state: State,
    events: RefCell<Vec<i32>>,
}

#[unsafe(no_mangle)]
extern "C" fn metadata_read(token: u64, kind: i32) -> u64 {
    // All callbacks are synchronous within query.
    let probe = unsafe { &*(token as *const Probe) };
    probe.events.borrow_mut().push(kind);
    let layout = &probe.state.layout;
    match kind {
        0 => layout.pending.len() as u64,
        1 => layout.items.len() as u64,
        2 => u64::from(layout.hook.is_some()),
        3 => layout.index.len() as u64,
        _ => unreachable!(),
    }
}

fn exercise(flags: u32, mode: i32, n: i32) {
    let data = Rc::new(RefCell::new(vec![255, 0, 42]));
    let copies = |flag| if flags & flag != 0 { 3 } else { 0 };
    let state = State {
        extra: 11,
        layout: Layout {
            pending: vec![data.clone(); copies(1)].into(),
            items: vec![data.clone(); copies(2)],
            hook: (flags & 4 != 0).then(|| data.clone()),
            index: (0..copies(8))
                .map(|i| (format!("α{i}"), data.clone()))
                .collect(),
        },
    };
    let probe = Probe {
        state,
        events: RefCell::default(),
    };
    let s = &probe.state;
    let owners = Rc::strong_count(&data);
    let guard = data.borrow_mut();
    let expected = catch_unwind(AssertUnwindSafe(|| {
        if mode == 4 {
            return i64::from(idle(s));
        }
        let result = match mode {
            0 | 1 => run(s, n, 4u8),
            2 => middle(s, n),
            _ => outer(s, n),
        };
        match result {
            Ok(value) => value as i64,
            Err(error) => i64::from(error) + (1 << 32),
        }
    }))
    .ok();
    let value = unsafe { query(&raw const probe as u64, mode, n) };
    assert_eq!(
        (unsafe { blood_last_trap_code() } == 0).then_some(value),
        expected
    );
    let trace: &[i32] = match mode {
        4 if flags & 4 != 0 => &[2],
        4 => &[2, 3],
        _ if flags & 4 != 0 => &[2],
        _ if flags & 1 != 0 => &[2, 0, 0],
        _ if flags & 2 != 0 => &[2, 0, 1, 0],
        _ if n == 13 => &[2, 0, 1],
        _ => &[2, 0, 1, 1, 3],
    };
    assert_eq!(probe.events.take(), trace);
    assert_eq!(Rc::strong_count(&data), owners);
    assert_eq!(*guard, [255, 0, 42]);
    assert!(
        s.layout
            .pending
            .iter()
            .chain(&s.layout.items)
            .chain(s.layout.index.values())
            .chain(&s.layout.hook)
            .all(|item| Rc::ptr_eq(item, &data))
    );
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for flags in 0..16 {
        for mode in 0..5 {
            for n in [i32::MIN, 13, i32::MAX] {
                exercise(flags, mode, n);
            }
        }
    }
    unsafe { blood_thread_leave() }
}
