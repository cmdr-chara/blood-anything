use std::rc::Weak;

struct Seed(u64);
struct Counter(u64);
impl IntoIterator for Seed {
    type Item = u64;
    type IntoIter = Counter;
    fn into_iter(self) -> Counter {
        Counter(self.0 + 3)
    }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.0 = self.0.checked_sub(1)?;
        Some(self.0)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.0 as usize, Some(self.0 as usize))
    }
}

#[link(name = "rc_owner", kind = "static")]
unsafe extern "C" {
    fn fresh(n: u64) -> u64;
    fn alias(token: u64, mode: i32) -> u64;
    fn poll_slot(left: u64) -> u64;
}

// Each pending strong reference corresponds to exactly one returned owner.
// Only the weak identity remains in the registry once the result is adopted.
type Slot = (Weak<RefCell<Counter>>, Option<Shared<Counter>>);
thread_local! {
    static REGISTRY: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
extern "C" fn install(left: u64) -> u64 {
    REGISTRY.with_borrow_mut(|slots| {
        let handle = Rc::new(RefCell::new(Counter(left)));
        slots.push((Rc::downgrade(&handle), Some(handle)));
        slots.len() as u64
    })
}

#[unsafe(no_mangle)]
extern "C" fn retain_slot(token: u64) {
    REGISTRY.with_borrow_mut(|slots| {
        let (weak, pending) = &mut slots[token as usize - 1];
        assert!(pending.is_none());
        *pending = Some(weak.upgrade().unwrap());
    })
}

fn adopt(token: u64) -> Handle<Counter> {
    let cell = REGISTRY.with_borrow_mut(|slots| slots[token as usize - 1].1.take().unwrap());
    Handle { cell }
}

fn main() {
    for n in [0, 1, 5] {
        let token = unsafe { fresh(n) };
        let first = adopt(token);
        let independent = adopt(unsafe { fresh(n) });
        let reference = share(Seed(n));
        assert!(!Rc::ptr_eq(&first.cell, &independent.cell));
        assert_eq!(first.size_hint(), reference.size_hint());
        let writer = first.cell.borrow_mut();
        let other_writer = reference.cell.borrow_mut();
        let second = adopt(unsafe { alias(token, 0) });
        let mut expected = reference.clone();
        assert!(Rc::ptr_eq(&first.cell, &second.cell));
        assert!(second.cell.try_borrow().is_err());
        assert_eq!(
            Rc::strong_count(&first.cell),
            Rc::strong_count(&reference.cell)
        );
        drop((writer, other_writer));

        let reader = second.cell.borrow();
        let third = adopt(unsafe { alias(token, 1) });
        let mut other = (&reference).into_iter();
        assert!(Rc::ptr_eq(&second.cell, &third.cell));
        assert!(third.cell.try_borrow_mut().is_err());
        assert_eq!(
            Rc::strong_count(&first.cell),
            Rc::strong_count(&reference.cell)
        );
        drop(reader);
        for i in 0..n + 5 {
            let actual = if i % 2 == 0 { &second } else { &third };
            let wanted = if i % 2 == 0 {
                expected.next()
            } else {
                other.next()
            };
            let mut cursor = actual.cell.borrow_mut();
            let result = unsafe { poll_slot(cursor.0) };
            cursor.0 = result / 1000;
            assert_eq!(result % 1000, wanted.unwrap_or(999));
            drop(cursor);
            assert_eq!(first.size_hint(), reference.size_hint());
        }
        assert_eq!(independent.size_hint().1, Some((n + 3) as usize));
        drop((first, second, third, independent));
        REGISTRY.with_borrow(|slots| assert!(slots.iter().all(|(w, _)| w.upgrade().is_none())));
    }
}
