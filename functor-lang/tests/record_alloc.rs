//! Building and copying a record shares its field names, so its size doesn't
//! change how many allocations it takes. Measured with a counting allocator;
//! one test per binary keeps the count clean.

use functor_lang::{NoHost, Session, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Allocations to build a record of `fields` fields, and to update one.
fn allocations(fields: usize) -> [usize; 2] {
    let record: Vec<String> = (0..fields).map(|i| format!("f{i}: 1.0")).collect();
    let src = format!(
        "let build = (_n) => {{ {} }}\nlet update = (r) => {{ r with f0: 2.0 }}\n",
        record.join(", ")
    );
    let module = functor_lang::lower(functor_lang::parse(&src).expect("parse")).expect("lower");
    let Ok(session) = Session::load(&module, &mut NoHost) else {
        panic!("module should load");
    };
    let count = |name: &str, arg: Value| {
        let args = vec![arg];
        let before = ALLOCATIONS.load(Ordering::Relaxed);
        let out = session.call(name, args, &mut NoHost).unwrap();
        (ALLOCATIONS.load(Ordering::Relaxed) - before, out)
    };
    let (build, record) = count("build", Value::Number(0.0));
    let (update, _) = count("update", record);
    [build, update]
}

#[test]
fn a_record_of_any_size_takes_the_same_allocations() {
    assert_eq!(allocations(20), allocations(2));
}
