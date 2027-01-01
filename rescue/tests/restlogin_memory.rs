//! No memory that app/restlogin.rs frees, or app/sys.rs with what a job said,
//! still holds the password.  A test program of its own: its allocator looks
//! at what is freed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use bko_rescue::app::restlogin::Address;
use bko_rescue::app::sys::{Cmd, RealSys, Sys as _};
use bko_rescue::secret::Secret;

struct Watch;

#[global_allocator]
static WATCH: Watch = Watch;

thread_local! {
    /// How many blocks this thread freed with the password in them; None
    /// when not watching.
    static FREED: Cell<Option<usize>> = const { Cell::new(None) };
}

// SAFETY: every block comes from System and goes back to it, with the layout
// it was asked for with.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Zeroed, so that `dealloc` reads no byte that was never written.
        // SAFETY: the caller's promises are the same.
        unsafe { System.alloc_zeroed(layout) }
    }

    // `realloc` is the trait's own: a new block, a copy, and `dealloc`.
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // autorewritten
        // Only blocks of bytes: others may have padding, which isn't to be read.
        if let (Some(n), 1) = (FREED.get(), layout.align()) {
            // SAFETY: the block is still allocated, and the caller's alone.
            // All of it is initialised: zeroed at first (`alloc`), and only
            // bytes were written since (what is watched has its blocks of
            // alignment 1 in `Vec<u8>`s and the like).
            let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
            FREED.set(Some(n + usize::from(has_password(bytes))));
        }
        // SAFETY: `block` is System's, with this layout (`alloc`).
        unsafe { System.dealloc(block, layout) }
    }
}

/// Whether BYTES hold any of a password made of `|`s, raw or encoded.
fn has_password(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|w| w == b"||") || bytes.windows(3).any(|w| w.eq_ignore_ascii_case(b"%7c"))
}

/// How many blocks WORK frees with the password in them.
fn freed_with_password(work: impl FnOnce()) -> usize {
    FREED.set(Some(0));
    work();
    FREED.take().unwrap()
}

#[test]
fn no_freed_memory_holds_the_password() {
    // autorewritten
    // The check itself sees a block freed as it is, and one that grew.
    assert_eq!(freed_with_password(|| drop(black_box(vec![b'|'; 40]))), 1);
    let grew = freed_with_password(|| {
        let mut bytes = Vec::new();
        for _ in 0..40 {
            black_box(&mut bytes).push(b'|');
        }
        // What is left at the end is not what counts here.
        black_box(&mut bytes).fill(0);
        drop(black_box(bytes));
    });
    assert!(grew > 0);

    let pw = Secret::from_bytes(&[b'|'; 40]);
    let new = freed_with_password(|| assert!(Address::new("rest:http://m@nas/x", &pw).is_some()));
    assert_eq!(new, 0, "new, and the drop");

    let file = std::env::temp_dir().join(format!("bko-restlogin-memory-{}", std::process::id()));
    let read = |held: &[u8]| {
        std::fs::write(&file, held).unwrap();
        let mut address = None;
        let freed = freed_with_password(|| address = Address::read(&file).ok());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(freed, 0, "read");
        address
    };
    assert!(read(&[b'|'; 5000]).is_some());
    assert!(read(&[&[b'|'; 4000][..], b"\xff"].concat()).is_none(), "refused");

    for (password, said) in [
        // Three forms, each of its own length: as the address has it, encoded, and raw.
        ("|%7c".repeat(20), ["|%7c".repeat(20), "%7C".repeat(40), "|".repeat(40)].join(" ")),
        // Shorter than the `REDACTED` that takes its place.
        ("%7c".to_string(), "%7C %7c".to_string()),
    ] {
        let address = read(format!("rest:http://m:{password}@h/x").as_bytes()).unwrap();
        let freed = freed_with_password(|| assert!(!has_password(&address.scrub(said.as_bytes()))));
        assert_eq!(freed, 0, "scrub: {said}");
    }
}

/// What a job wrote on standard error is wiped once the password is out of it.
#[test]
fn no_freed_memory_holds_what_a_job_said_of_it() {
    // autorewritten
    let dir = std::env::temp_dir().join(format!("bko-restlogin-job-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("repo-url");
    std::fs::write(&file, format!("rest:http://m:{}@h/x", "%7C".repeat(40))).unwrap();
    // More than one read's worth, so a buffer that grows would show too.
    let script = "for i in 1 2 3 4 5 6 7 8; do echo \"no $RUSTIC_REPOSITORY\"; done >&2";
    let mut cmd = Cmd::new("/bin/sh".as_ref(), vec!["-c".into(), script.into()]);
    cmd.repo_file = Some(file);
    let mut job = RealSys::new(dir.clone(), dir.clone()).start(cmd);
    let mut said = None;
    let freed = freed_with_password(|| {
        while said.is_none() {
            said = job.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(said.unwrap().stderr_text(), "no rest:http://m:REDACTED@h/x\n".repeat(8));
    assert_eq!(freed, 0);
}
