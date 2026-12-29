// Appended to the thread-local Weak fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};
#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn tls_read(mode: i32, fail: i32) -> i32;
}

thread_local! {
    static TICKET: RefCell<Option<Rc<Item>>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn tls_acquire(op: i32) -> u64 {
    let value = catch_unwind(|| match op {
        0 => DIRECT.with(|v| v.borrow().upgrade()),
        1 => OPTIONAL.with(|v| v.borrow().as_ref().and_then(Weak::upgrade)),
        _ => unreachable!(),
    });
    match value {
        Ok(Some(owner)) => {
            let token = Rc::as_ptr(&owner) as u64;
            assert!(TICKET.replace(Some(owner)).is_none());
            token
        }
        Ok(None) => 0,
        Err(_) => 1,
    }
}

#[unsafe(no_mangle)]
extern "C" fn tls_drop(token: u64) {
    let owner = TICKET.take().unwrap();
    assert_eq!(token, Rc::as_ptr(&owner) as u64);
    assert_eq!(owner.0, [0, 255]);
    assert_eq!(Rc::strong_count(&owner), 2);
}

fn run(mode: i32, scenario: i32, fail: bool) {
    let item = Rc::new(Item(vec![0, 255]));
    let other = Rc::new(Item(vec![42]));
    let expired = Weak::new();
    let link = if scenario == 1 {
        expired
    } else {
        Rc::downgrade(&item)
    };
    let decoy = Rc::downgrade(&other);
    DIRECT.set(if mode == 4 {
        decoy.clone()
    } else {
        link.clone()
    });
    OPTIONAL.set(if scenario == 2 {
        None
    } else if mode == 4 {
        Some(link.clone())
    } else {
        Some(decoy)
    });
    drop(link);
    DIRECT.with(|d| {
        OPTIONAL.with(|o| {
            let _direct = (scenario == 3).then(|| d.borrow_mut());
            let _optional = (scenario == 4).then(|| o.borrow_mut());
            let expected = catch_unwind(AssertUnwindSafe(|| {
                let value = match mode {
                    0 | 1 => direct(1u8),
                    2 => first(),
                    3 => second(),
                    4 => optional(),
                    _ => unreachable!(),
                };
                let Some(owner) = value else { return 0 };
                assert!(Rc::ptr_eq(&owner, &item));
                assert_eq!(Rc::strong_count(&item), 2);
                assert!(!fail);
                1
            }))
            .ok();
            let result = unsafe { tls_read(mode, i32::from(fail)) };
            let actual = (unsafe { blood_last_trap_code() } == 0).then_some(result);
            assert_eq!(expected, actual, "{mode}/{scenario}/{fail}");
            if let Some(owner) = TICKET.take() {
                assert!(fail && actual.is_none() && Rc::ptr_eq(&owner, &item));
            }
        })
    });
    assert_eq!(Rc::strong_count(&item), 1);
    assert_eq!(Rc::strong_count(&other), 1);
    DIRECT.set(Weak::new());
    OPTIONAL.set(None);
    assert_eq!(Rc::weak_count(&item), 0);
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..5 {
        for scenario in 0..5 {
            for fail in [true, false] {
                run(mode, scenario, fail);
            }
        }
    }
    unsafe { blood_thread_leave() };
}
