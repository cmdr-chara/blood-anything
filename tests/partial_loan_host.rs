use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "probe", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn visit(mode: i32, at: u32, value: i32, linked: bool) -> i32;
}
thread_local! {
    static TRACE: RefCell<Vec<(i32, i32)>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
extern "C" fn observe(value: i32, edge: i32) {
    TRACE.with_borrow_mut(|log| log.push((value, edge)));
}

fn exercise(mode: i32, at: u32, value: i32, linked: bool) {
    let layer = |a, b, x, y| Layer {
        nodes: vec![
            Node {
                value: a,
                parent: x,
            },
            Node {
                value: b,
                parent: y,
            },
        ],
        hidden: Box::new(|| panic!("hidden")),
    };
    let cache = Rc::new(8);
    let mut g = Graph {
        left: layer(3, 4, Some(1), None),
        right: layer(5, 6, None, Some(0)),
        cache: Rc::clone(&cache),
    };
    let state = |g: &Graph| {
        g.left
            .nodes
            .iter()
            .chain(&g.right.nodes)
            .map(|n| (n.value, n.parent.unwrap_or(100) as i32))
            .collect::<Vec<_>>()
    };
    let before = state(&g);
    let ptrs = (g.left.nodes.as_ptr(), g.right.nodes.as_ptr());
    let edge = linked.then_some(7);
    let expected = catch_unwind(AssertUnwindSafe(|| match mode {
        0 => {
            let mut a = A { graph: &mut g };
            a.update(at, value, edge);
            a.value(at)
        }
        1 => {
            let mut b = B(&mut g);
            b.update(at, value, edge);
            b.value(at)
        }
        2 => maybe(&mut A { graph: &mut g }, at, edge) as i32,
        3 => read(&A { graph: &mut g }, at),
        _ => A { graph: &mut g }.value(at),
    }))
    .ok();
    assert!(Rc::ptr_eq(&g.cache, &cache));
    assert_eq!(ptrs, (g.left.nodes.as_ptr(), g.right.nodes.as_ptr()));
    let actual = unsafe { visit(mode, at, value, linked) };
    let returned = unsafe { blood_last_trap_code() } == 0;
    assert_eq!(
        expected,
        returned.then_some(actual),
        "mode {mode}, index {at}"
    );
    let trace = TRACE.take();
    if returned {
        assert_eq!(trace, state(&g));
    } else {
        assert_eq!(before, state(&g));
        assert!(trace.is_empty());
    }
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..5 {
        for linked in [false, true] {
            for value in [i32::MIN, 0, i32::MAX] {
                for at in [0, 2, 1, u32::MAX] {
                    exercise(mode, at, value, linked);
                }
            }
        }
    }
    unsafe { blood_thread_leave() };
}
