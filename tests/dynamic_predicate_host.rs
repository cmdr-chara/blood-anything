// Appended to test_dynamic_predicate. Both paths use the original trait object.
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn run_label(token: u64, mode: i32, key: i32) -> i32;
}

const KEYS: [&str; 3] = [SPECIAL, "", "other"];

thread_local! {
    static VALUE: RefCell<Kind> = RefCell::new(Kind::Empty);
    static CALLS: RefCell<Vec<(i32, usize)>> = RefCell::new(Vec::new());
    static STATE: RefCell<i32> = RefCell::new(0);
}

struct Reader(i32);

impl Reader {
    fn observe(&self, op: i32) {
        VALUE.with_borrow(|value| {
            let (Kind::Label(object) | Kind::Other(object)) = value else {
                unreachable!()
            };
            assert!(std::ptr::eq(Rc::as_ptr(object).cast::<Self>(), self));
            CALLS.with_borrow_mut(|events| events.push((op, Rc::strong_count(object))));
        });
        STATE.with_borrow_mut(|state| *state = *state * 10 + op);
        assert_ne!(op, self.0, "reader failed");
    }
}

impl Labels for Reader {
    fn name(&self) -> &str {
        self.observe(2);
        SPECIAL
    }

    fn aliases(&self) -> &[&'static str] {
        self.observe(3);
        &["before", "", SPECIAL]
    }

    fn tracked(&self) -> &str {
        unreachable!()
    }
}

#[unsafe(no_mangle)]
extern "C" fn test_label(token: u64, op: i32, key: i32) -> i32 {
    VALUE.with_borrow(|value| {
        assert_eq!(token, std::ptr::from_ref(value) as u64);
        if op < 2 {
            assert_eq!(key, -1);
            return matches!((op, value), (0, Kind::Label(_)) | (1, Kind::Other(_))) as i32;
        }
        let (Kind::Label(object) | Kind::Other(object)) = value else {
            unreachable!()
        };
        let key = KEYS[key as usize];
        catch_unwind(AssertUnwindSafe(|| match op {
            2 => object.name() == key,
            3 => object.aliases().contains(&key),
            _ => unreachable!(),
        }))
        .map(i32::from)
        .unwrap_or(-1)
    })
}

fn run(port: bool, mode: i32, index: i32, locked: bool) -> (Option<i32>, Vec<(i32, usize)>, i32) {
    let result = STATE.with(|state| {
        let _loan = locked.then(|| state.borrow());
        VALUE.with_borrow(|value| {
            if port {
                let raw = unsafe { run_label(std::ptr::from_ref(value) as u64, mode, index) };
                return (unsafe { blood_last_trap_code() } == 0).then_some(raw);
            }
            let key = KEYS[index as usize];
            catch_unwind(AssertUnwindSafe(|| match mode {
                0 | 1 => matches_label(value, key, 3u8),
                2 => middle(value, key),
                3 => outer(value, key),
                4 => fixed(value),
                5 => alternate(value, key),
                _ => unreachable!(),
            }))
            .ok()
            .map(i32::from)
        })
    });
    (result, CALLS.take(), STATE.take())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for failure in [0, 2, 3] {
        let reader = Rc::new(Reader(failure));
        for value in [
            Kind::Empty,
            Kind::Label(reader.clone()),
            Kind::Other(reader.clone()),
        ] {
            VALUE.set(value);
            for locked in [false, true] {
                for mode in 0..6 {
                    for key in 0..3 {
                        assert_eq!(
                            run(false, mode, key, locked),
                            run(true, mode, key, locked),
                            "{failure}/{locked}/{mode}/{key}"
                        );
                    }
                }
            }
        }
        VALUE.set(Kind::Empty);
        assert_eq!(Rc::strong_count(&reader), 1);
    }
    unsafe { blood_thread_leave() };
}
