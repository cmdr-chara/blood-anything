// Appended to the three-crate fixture in test_temporary_rc_method_workspace.
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static TEMP: RefCell<Option<Handle>> = const { RefCell::new(None) };
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn project(mode: i32) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn op(mode: i32, ticket: u64) -> i64 {
    match mode {
        0 => SLOT.with(|s| s.try_borrow_mut().map_or(-1, |v| i64::from(v.is_some()))),
        1 => i64::from(
            catch_unwind(|| {
                SLOT.with_borrow_mut(|s| *s = Some(Rc::new(RefCell::new(Model::new()))));
            })
            .is_ok(),
        ),
        2 => {
            assert!(TEMP.replace(SLOT.with_borrow(Clone::clone)).is_none());
            1021
        }
        3 => 0,
        4..=7 => {
            assert_eq!(ticket, 1021);
            let value = catch_unwind(|| {
                let owner = TEMP.take().unwrap();
                let guard = owner.borrow();
                match mode {
                    4 => guard.read(),
                    5 => guard.id,
                    6 => guard.left.read(),
                    7 => guard.right.read(),
                    _ => unreachable!(),
                }
            });
            value.map_or(1 << 32, i64::from)
        }
        _ => unreachable!(),
    }
}

fn run(port: bool, mode: i32, action: i32) -> (Option<i32>, Option<i32>, Vec<i32>) {
    ACTION.set(action);
    LOG.take();
    let alias = matches!(action, 2 | 5).then(acquire);
    let exclusive = alias
        .as_ref()
        .filter(|_| action == 2)
        .map(|v| v.borrow_mut());
    let shared = alias.as_ref().filter(|_| action == 5).map(|v| v.borrow());
    let result = if port {
        // SAFETY: entered this thread, scalar ABI.
        unsafe {
            let n = project(mode);
            (blood_last_trap_code() == 0).then_some(n)
        }
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 => local(),
            1 => mid::count(),
            2 => mid::read(),
            3 => mid::left(),
            4 => mid::right(),
            5 => mid::wider() as i32,
            6 | 7 => mid::tagged(255u8),
            8 => top::outer(),
            9 => top::again(),
            12 => i32::from(mid::compare()),
            _ => top::conditional(mode == 10),
        }))
        .ok()
    };
    ACTION.set(0);
    assert!(TEMP.take().is_none());
    drop((shared, exclusive));
    drop(alias);
    let after = SLOT.take().map(|v| {
        assert_eq!(Rc::strong_count(&v), 1);
        let id = v.borrow_mut().id;
        id
    });
    (result, after, LOG.take())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    // SAFETY: matching entry and exit on this thread.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..13 {
        for action in 0..7 {
            let expected = run(false, mode, action);
            assert_eq!(run(true, mode, action), expected, "{mode} {action}");
            if mode != 1 && mode != 10 && action >= 3 {
                assert_eq!(expected.1, Some(91));
                assert_eq!(expected.0.is_none(), matches!(action, 4 | 6));
            }
        }
    }
    unsafe { blood_thread_leave() };
}
