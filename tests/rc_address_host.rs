// Linked to the Blood library in test_expose_address. Tokens intentionally
// have no arithmetic relation to the addresses of the live allocations.
thread_local! {
    static FIRST: Handle = Handle(Rc::new(RefCell::new(17)));
    static SECOND: Handle = Handle(Rc::new(RefCell::new(17)));
    static WIDE: Slot<[u8]> = Rc::new(RefCell::new([0, 255, 99]));
    static LOG: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[link(name = "address", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn resolve(first: u64, second: u64, mode: i32) -> u64;
}

#[unsafe(no_mangle)]
extern "C" fn lookup(token: u64) -> u64 {
    LOG.with_borrow_mut(|log| log.push(token));
    match token {
        7 => FIRST.with(|a| Rc::as_ptr(&a.0) as usize as u64),
        13 => SECOND.with(|a| Rc::as_ptr(&a.0) as usize as u64),
        21 => WIDE.with(|a| Rc::as_ptr(a) as *const () as usize as u64),
        _ => 0,
    }
}

fn compare(first: u64, second: u64, mode: i32, expected: Result<usize, ()>, calls: &[u64]) {
    // SAFETY: scalar ABI on the entered thread. Check the trap immediately.
    let actual = unsafe {
        let address = resolve(first, second, mode);
        if blood_last_trap_code() == 0 {
            Ok(address)
        } else {
            Err(())
        }
    };
    assert_eq!(actual, expected.map(|address| address as u64));
    assert_eq!(LOG.take(), calls);
}

fn projections(a: &Handle, b: &Handle) {
    let pair = |left: &Handle, right: &Handle, key| Pair {
        left: left.0.clone(),
        right: right.0.clone(),
        key,
    };
    let rows = Rows {
        entries: vec![pair(a, b, 0), pair(b, a, 1), pair(a, b, 2)],
        owners: vec![b.0.clone(), a.0.clone(), b.0.clone()],
    };
    let missing = Handle(Rc::new(RefCell::new(17)));
    for (token, value) in [(7, a), (13, b), (31, &missing)] {
        let item = &value.0;
        compare(token, 0, 7, Ok(find(&rows, item, 1u8).unwrap_or(99)), &[]);
        compare(token, 0, 8, Ok(find(&rows, item, 1u8).unwrap_or(99)), &[]);
        compare(token, 0, 9, Ok(first_lookup(&rows, item).unwrap_or(99)), &[]);
        compare(token, 0, 10, Ok(second_lookup(&rows, item).unwrap_or(99)), &[]);
        compare(token, 0, 11, Ok(contains(&rows, item) as usize), &[]);
        if token != 31 {
            compare(token, 0, 15, Ok(expose(&pair(value, b, 3))), &[token]);
        }
        for (other, handle) in [(7, a), (13, b)] {
            let left = pair(value, b, 3);
            let right = pair(a, handle, 3);
            compare(token, other, 12, Ok(crossed(&left, &right) as usize), &[]);
            for (mode, key) in [(13, 3), (14, 5)] {
                let same = selected(&pair(a, value, 3), &pair(b, handle, key));
                compare(token, other, mode, Ok(same as usize), &[]);
            }
            let distinct = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                assert!(!crossed(&left, &right));
                0
            }));
            compare(token, other, 16, distinct.map_err(|_| ()), &[]);
        }
    }
}

fn main() {
    // SAFETY: enter and leave the Blood runtime once on this thread.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    FIRST.with(|a| {
        SECOND.with(|b| {
            let alias = Handle(a.0.clone());
            projections(&alias, b);
            let mut held = alias.0.borrow_mut();
            *held = u32::MAX;
            let shared = b.0.borrow();
            projections(a, b);
            for (token, handle) in [(7, a), (7, &alias), (13, b)] {
                compare(token, 7, 0, Ok(address(handle)), &[token]);
                for mode in [1, 2] {
                    compare(token, 7, mode, Ok(address_of(&handle.0)), &[token]);
                }
                compare(token, 7, 3, Ok(further(handle)), &[token]);
                let calls = if token == 7 { &[][..] } else { &[token][..] };
                compare(
                    token,
                    7,
                    5,
                    Ok(checked(handle, a).unwrap_or_else(usize::from)),
                    calls,
                );
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    require_distinct(handle, a)
                }))
                .map_err(|_| ());
                compare(token, 7, 6, result, calls);
            }
            assert_eq!(Rc::strong_count(&a.0), 2);
            assert_eq!(Rc::strong_count(&b.0), 1);
            assert_eq!(*held, u32::MAX);
            assert_eq!(*shared, 17);
        })
    });
    WIDE.with(|bytes| {
        let held = bytes.borrow_mut();
        compare(21, 7, 4, Ok(wide(bytes)), &[21]);
        assert_eq!(&*held, &[0, 255, 99]);
    });
    unsafe { blood_thread_leave() };
}
