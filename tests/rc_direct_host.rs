// Linked to the translated LocalKey<Rc<_>> accessors.
use std::panic::catch_unwind;
use std::sync::Mutex;

static DROPS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
thread_local! {
    static RETAINED: RefCell<Option<Handle>> = const { RefCell::new(None) };
}

impl Drop for Payload {
    fn drop(&mut self) {
        DROPS.lock().unwrap().push(self.0.clone());
    }
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn fetch(mode: i32) -> u64;
}

#[unsafe(no_mangle)]
extern "C" fn retain_one() -> u64 {
    match catch_unwind(|| INSTANCE.with(Rc::clone)) {
        Ok(owner) => {
            assert!(RETAINED.replace(Some(owner)).is_none());
            347
        }
        Err(_) => 0,
    }
}

fn invoke(port: bool, mode: i32) -> Result<Handle, ()> {
    if !port {
        return catch_unwind(|| match mode {
            0 => handle(),
            1 => by_trait(),
            2 => by_method(),
            3 => reborrow(),
            4 | 5 => tagged(255u8),
            _ => outer(255),
        })
        .map_err(|_| ());
    }
    // SAFETY: scalar ABI only, runtime entered on this thread.
    let (ticket, trap) = unsafe {
        let ticket = fetch(mode);
        (ticket, blood_last_trap_code())
    };
    let owned = RETAINED.take();
    if trap != 0 {
        assert!(owned.is_none());
        return Err(());
    }
    assert_eq!(ticket, 347);
    Ok(owned.unwrap())
}

fn exercise(port: bool, mode: i32) {
    if port {
        // SAFETY: matching enter and leave calls on the worker thread.
        unsafe { assert_eq!(blood_thread_enter(), 0) };
    }
    assert!(invoke(port, mode).is_err());
    assert_eq!(COUNT.get(), 1);
    let retained = invoke(port, mode).unwrap();
    assert_eq!(Rc::strong_count(&retained), 2);
    let mut held = retained.borrow_mut();
    assert_eq!(held.0, [0, 255, 2]);
    for index in 0..=6 {
        let alias = invoke(port, index).unwrap();
        assert!(Rc::ptr_eq(&retained, &alias));
        assert_eq!(Rc::strong_count(&alias), 3);
        assert!(alias.try_borrow().is_err());
        held.0.push(index as u8);
    }
    drop(held);
    assert_eq!(Rc::strong_count(&retained), 2);
    assert_eq!(COUNT.get(), 2);
    if port {
        unsafe { blood_thread_leave() };
    }
}

fn main() {
    for mode in 0..=6 {
        // Fresh keys on each thread exercise first access, retry and teardown.
        for port in [false, true] {
            std::thread::spawn(move || exercise(port, mode))
                .join()
                .unwrap();
            let drops = std::mem::take(&mut *DROPS.lock().unwrap());
            assert_eq!(drops, [vec![0, 255, 2, 0, 1, 2, 3, 4, 5, 6]]);
        }
    }
}
