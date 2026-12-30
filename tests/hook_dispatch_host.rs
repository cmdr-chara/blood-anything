// Appended to the source of test_optional_virtual_dispatch.
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Custom(Rc<RefCell<Vec<u8>>>);

impl Hook for Custom {
    fn run(&self, node: &Node, ctx: &mut Ctx, x: i32, y: i32) -> i32 {
        assert!(Rc::ptr_eq(&self.0, &node.log));
        assert!(Rc::ptr_eq(&self.0, &ctx.data));
        self.0.borrow_mut().push(0xfe);
        ctx.n += 3;
        if y == 8 {
            panic!("override");
        }
        // Re-enter the same owner through the trait's default method.
        node.show(ctx);
        node.base(ctx, x, y)
    }
    fn tracked(&self, _: &Node, _: &mut Ctx) -> i32 {
        0
    }
}

impl Drop for Custom {
    fn drop(&mut self) {
        self.0.borrow_mut().push(0xff)
    }
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn route(owner: u64, context: u64, mode: i32, x: i32, y: i32) -> i32;
}

// SAFETY: the shared Node and exclusive Ctx remain live until route
// returns. Each callback ends its borrows before returning to Blood.
#[unsafe(no_mangle)]
extern "C" fn has_hook(owner: u64) -> i32 {
    let node = unsafe { &*(owner as *const Node) };
    i32::from(node.callback().is_some())
}

#[unsafe(no_mangle)]
extern "C" fn invoke_hook(owner: u64, context: u64, arm: i32, x: i32, y: i32) -> i32 {
    let node = unsafe { &*(owner as *const Node) };
    let ctx = unsafe { &mut *(context as *mut Ctx) };
    if arm < 4 {
        assert_eq!(node.callback().is_some(), arm % 2 == 1);
    }
    catch_unwind(AssertUnwindSafe(|| match arm {
        0 | 6 => node.base(ctx, x, y),
        1 => node.callback().unwrap().run(node, ctx, x, y),
        2 | 4 => {
            node.notify_base(ctx);
            0
        }
        3 => {
            node.callback().unwrap().notify(node, ctx);
            0
        }
        _ => unreachable!(),
    }))
    .unwrap_or(-1000)
}

fn exercise(port: bool, mode: i32, active: bool) -> Vec<(Option<i32>, i32, Vec<u8>)> {
    let log = Rc::new(RefCell::new(vec![128, 0]));
    let mut ctx = Ctx {
        data: log.clone(),
        n: 5,
    };
    let node = Node {
        id: 101,
        log: log.clone(),
        slot: active.then(|| Box::new(Custom(log.clone())) as Box<dyn Hook>),
    };
    let mut trace = Vec::new();
    for (x, y) in [(1, 3), (8, 2), (4, 7), (9, 2), (6, 9), (5, 1)] {
        let loan = (x == 4).then(|| log.borrow());
        let result = if port {
            let value = unsafe { route(&raw const node as u64, &raw mut ctx as u64, mode, x, y) };
            (unsafe { blood_last_trap_code() } == 0).then_some(value)
        } else {
            catch_unwind(AssertUnwindSafe(|| match mode {
                0 | 1 => tagged(&node, &mut ctx, x, y, 2u8),
                2 => outer(&node, &mut ctx, x, y, 2),
                3 => {
                    node.show(&mut ctx);
                    0
                }
                4 | 5 => select(&node, &mut ctx, x, y, 2u8),
                6 => relay(&node, &mut ctx, x, y, 2),
                7 => top(&node, &mut ctx, x, y, 2),
                8 => {
                    let hook = Custom(Rc::new(RefCell::new(Vec::new())));
                    hook.notify(&node, &mut ctx);
                    0
                }
                _ => {
                    let hook = Custom(Rc::new(RefCell::new(Vec::new())));
                    hook.default_run(&node, &mut ctx, x, y)
                }
            }))
            .ok()
        };
        drop(loan);
        assert_eq!(Rc::strong_count(&log), 3 + usize::from(active));
        trace.push((result, ctx.n, log.borrow().clone()));
    }
    drop(node);
    assert_eq!(Rc::strong_count(&log), 2);
    trace.push((None, ctx.n, log.borrow().clone()));
    trace
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..10 {
        for active in [false, true] {
            assert_eq!(exercise(false, mode, active), exercise(true, mode, active));
        }
    }
    unsafe { blood_thread_leave() };
}
