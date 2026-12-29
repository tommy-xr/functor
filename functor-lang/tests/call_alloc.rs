//! A call costs the same in a big program as in a small one: it shares the
//! session's globals. Measured with a counting allocator; one test per binary
//! keeps the count clean.

use functor_lang::{NoHost, Session};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Bytes one `tick` allocates beside `defs` other functions.
fn bytes_per_call(defs: usize) -> usize {
    let mut src = "let tick = (m) => m\n".to_string();
    for i in 0..defs {
        src += &format!("let other{i} = (x) => x\n");
    }
    let module = functor_lang::lower(functor_lang::parse(&src).unwrap()).unwrap();
    let Ok(session) = Session::load(&module, &mut NoHost) else {
        panic!("module should load");
    };
    let args = vec![functor_lang::Value::Number(1.0)];
    let before = BYTES.load(Ordering::Relaxed);
    session.call("tick", args, &mut NoHost).unwrap();
    BYTES.load(Ordering::Relaxed) - before
}

#[test]
fn a_call_costs_the_same_in_a_big_program() {
    assert_eq!(bytes_per_call(2000), bytes_per_call(1));
}
