// Appended to the builder fixture. The host keeps the actual Owner at a
// stable address until the last operation succeeds or unwinds.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn build_callbacks(token: u64, mode: i32, fail: i32) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn start_builder(token: u64, local: bool) -> u64 {
    let ctx = unsafe { &mut *(token as *mut Context) };
    let result = catch_unwind(AssertUnwindSafe(|| {
        if local {
            open(ctx, "B", None)
        } else {
            open(ctx, CLASS, Some("root"))
        }
    }));
    result.map_or(0, |owner| Box::into_raw(Box::new(owner)) as u64)
}

#[unsafe(no_mangle)]
extern "C" fn run_builder(ticket: u64, op: i32) -> bool {
    let owner = unsafe { Box::from_raw(ticket as *mut Owner) };
    catch_unwind(AssertUnwindSafe(move || {
        match op {
            0 => {
                owner.add("ø\0", change);
            }
            1 => owner.seed(lower),
            2 => {
                owner.add("dup", |v| v ^ 1);
            }
            3 => {
                owner.add("dup", |v| v ^ 2);
            }
            4 => wrap_again(&owner, "first", flip),
            5 => wrap(&owner, "second", lower),
            6 | 7 => {
                let key = if op == 6 { "x" } else { "ø\0" };
                wrap(&owner, key, move |v| v ^ key.len() as u8);
            }
            8 | 9 => {
                owner.add(if op == 8 { "x" } else { "ø\0" }, change);
            }
            -1 => return drop(owner),
            _ => unreachable!(),
        }
        assert_eq!(Box::into_raw(owner) as u64, ticket);
    }))
    .is_ok()
}

#[unsafe(no_mangle)]
extern "C" fn save_hook(token: u64, op: i32) -> bool {
    let ctx = unsafe { &mut *(token as *mut Context) };
    catch_unwind(AssertUnwindSafe(|| match op {
        0 => save(ctx, CLASS, lower),
        1 => save(ctx, "dup", change),
        2 | 3 => {
            let key = if op == 2 { "x" } else { "ø\0" };
            save(ctx, key, move |v| v ^ key.len() as u8);
        }
        4 => save(ctx, "dup", lower),
        5 => save(ctx, "end", change),
        _ => unreachable!(),
    }))
    .is_ok()
}

// Rust drops struct fields in declaration order, including the remaining
// fields when a destructor panics. Source locals drop in reverse order.
struct Frame {
    newer: Option<Owner>,
    older: Option<Owner>,
    context: *mut Context,
}

#[unsafe(no_mangle)]
extern "C" fn step_frame(id: u64, op: i32) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        let mut frame = if matches!(op, 0 | 4) {
            Box::new(Frame {
                newer: None,
                older: None,
                context: id as *mut Context,
            })
        } else {
            unsafe { Box::from_raw(id as *mut Frame) }
        };
        match op {
            0 | 5 => frame.older = Some(open(unsafe { &mut *frame.context }, "c", None)),
            1 => frame.newer = Some(open(unsafe { &mut *frame.context }, "d", None)),
            2 => frame.newer.as_ref().unwrap().seed(change),
            3 => frame.older.as_ref().unwrap().seed(lower),
            4 => save(unsafe { &mut *frame.context }, "first", flip),
            6 => frame.older.as_ref().unwrap().seed(change),
            7 => save(unsafe { &mut *frame.context }, "last", lower),
            8 => frame.newer.as_ref().unwrap().seed(flip),
            -1 => {
                drop(frame);
                return 1;
            }
            _ => unreachable!(),
        }
        Box::into_raw(frame) as u64
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
extern "C" fn save_pair(token: u64, op: i32, data: u32) -> bool {
    let ctx = unsafe { &mut *(token as *mut Context) };
    catch_unwind(AssertUnwindSafe(|| match op {
        0 | 1 => {
            let code = [Code::First, Code::Other][data as usize];
            save(ctx, "dup", move |v| v ^ code as u8);
        }
        2 | 3 => {
            let flag = data == 1;
            save(ctx, if op == 2 { "yes" } else { "no" }, move |v| {
                if flag { !v } else { v }
            });
        }
        4 | 5 => {
            let n = u8::try_from(data).unwrap();
            save(ctx, if op == 4 { "a" } else { "b" }, move |v| {
                v.wrapping_add(n)
            });
        }
        _ => unreachable!(),
    }))
    .is_ok()
}

fn run(port: bool, mode: i32, fail: i32, panic_after: bool) -> (bool, Vec<u8>, Vec<Vec<u8>>) {
    let hooks = Rc::new(RefCell::new(Vec::<Hook>::new()));
    let events = Rc::new(RefCell::new(vec![]));
    let mut ctx = Context {
        hooks: hooks.clone(),
        events: events.clone(),
        fail,
    };
    let conflict = (fail == 5).then(|| hooks.borrow());
    let ok = if port {
        unsafe {
            let result = build_callbacks(&mut ctx as *mut _ as u64, mode, i32::from(panic_after));
            blood_last_trap_code() == 0 && result == 1
        }
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            match mode {
                0 | 1 => attach(&mut ctx, 1u8),
                2 => inner(&mut ctx),
                3 => outer(&mut ctx),
                4 => local(&mut ctx),
                5 | 6 => adapted(&mut ctx, 1u8),
                7 => via(&mut ctx),
                8 => via_outer(&mut ctx),
                9 => repeated(&mut ctx),
                10 | 11 => repeated_generic(&mut ctx, 1u8),
                12 => repeat_inner(&mut ctx),
                13 => repeat_outer(&mut ctx),
                14 | 15 => direct_hooks(&mut ctx, 1u8),
                16 => direct_inner(&mut ctx),
                17 => direct_outer(&mut ctx),
                18 => direct_loop(&mut ctx),
                19 => direct_slice(&mut ctx),
                20 => two(&mut ctx),
                21 | 22 => mixed(&mut ctx, 1u8),
                23 => mixed_inner(&mut ctx),
                24 => mixed_outer(&mut ctx),
                25 => pairs(&mut ctx),
                _ => unreachable!(),
            }
            assert!(!panic_after);
        }))
        .is_ok()
    };
    drop(conflict);
    assert!(Rc::ptr_eq(&ctx.hooks, &hooks));
    assert_eq!(Rc::strong_count(&hooks), 2);
    assert_eq!(Rc::strong_count(&events), 2);
    let out = hooks
        .borrow()
        .iter()
        .map(|hook| {
            assert_eq!(Rc::strong_count(hook), 1);
            let alias = hook.clone();
            assert!(Rc::ptr_eq(&alias, hook));
            [0, 1, 128, 255].map(|n| alias(n)).to_vec()
        })
        .collect();
    hooks.borrow_mut().clear();
    drop(ctx);
    (ok, events.take(), out)
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
    }
    for mode in 0..26 {
        for fail in 0..8 {
            for panic_after in [true, false] {
                let expected = run(false, mode, fail, panic_after);
                let actual = run(true, mode, fail, panic_after);
                assert_eq!(expected, actual, "{mode}/{fail}/{panic_after}");
            }
        }
    }
    unsafe {
        blood_thread_leave();
    }
}
