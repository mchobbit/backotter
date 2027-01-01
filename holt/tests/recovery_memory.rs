//! No memory that recovery.rs and recoverycmd.rs free still holds the words
//! typed, or their numbers.  A test program of its own: its allocator looks
//! at what is freed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs::DirBuilder;
use std::hint::black_box;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::process::{Command, Stdio};

use bko_holt::{recovery, recoverycmd};

struct Watch;

#[global_allocator]
static WATCH: Watch = Watch;

thread_local! {
    /// How many blocks this thread freed with some of the words in them;
    /// None when not watching.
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
        // Only text, word numbers and letters: blocks of a wider alignment
        // may have padding, which isn't to be read.
        if let (Some(n), 1 | 2 | 4) = (FREED.get(), layout.align()) {
            // SAFETY: the block is still allocated, and the caller's alone.
            // All of it is initialised: zeroed at first (`alloc`), and only
            // bytes, u16s and chars were written since (what is watched puts
            // nothing else in blocks of these alignments).
            let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
            FREED.set(Some(n + usize::from(has_words(bytes, layout.align()))));
        }
        // SAFETY: `block` is System's, with this layout (`alloc`).
        unsafe { System.dealloc(block, layout) }
    }
}

/// Whether BYTES, a block of alignment ALIGN, hold any of GOOD's "winner",
/// of a mistake with "qq" in it (no word on the list has that), or a number.
fn has_words(bytes: &[u8], align: usize) -> bool {
    let q = u32::from('q').to_ne_bytes();
    match align {
        1 => bytes.windows(4).any(|w| w == b"winn") || bytes.windows(2).any(|w| w == b"qq"),
        2 => bytes.iter().any(|&b| b != 0),
        _ => bytes.windows(8).any(|w| w == [q, q].as_flattened()),
    }
}

/// How many blocks WORK frees with some of the words in them.
fn freed_with_words(work: impl FnOnce()) -> usize {
    FREED.set(Some(0));
    work();
    FREED.take().unwrap()
}

/// BIP39's first 12-word test vector (entropy 7f7f...7f).
const GOOD: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

#[test]
fn check_frees_no_words() {
    // The watch itself sees each kind.
    for seen in [
        freed_with_words(|| drop(black_box(b"a winner".to_vec()))),
        freed_with_words(|| drop(black_box(b"qq".to_vec()))),
        freed_with_words(|| drop(black_box(vec![2019u16]))),
        freed_with_words(|| drop(black_box(vec!['q'; 2]))),
    ] {
        assert_eq!(seen, 1);
    }
    let freed = freed_with_words(|| {
        let words = recovery::check(GOOD).unwrap();
        let mut password = recovery::password(&words);
        recovery::zeroize_string(&mut password);
    });
    assert_eq!(freed, 0, "the right words");
    for typed in [
        // Too many.
        &format!("{GOOD} {GOOD}"),
        "qqqqqq",
        // In lower case it is a byte longer.
        "İqqqqq",
    ] {
        let freed = freed_with_words(|| assert!(recovery::check(typed).is_err()));
        assert_eq!(freed, 0, "{typed}");
    }
}

/// The command, in a process of its own for its standard input.
#[test]
fn the_command_frees_no_words() {
    // autorewritten
    const OUT: &str = "BKO_HOLT_RECOVERY_MEMORY_OUT";
    // Not `var`: a child whose OUT isn't UTF-8 would start children too.
    if let Some(out) = std::env::var_os(OUT) {
        let args = [out.into_string().unwrap(), "--json".to_string()];
        let freed = freed_with_words(|| assert_eq!(recoverycmd::main(&args), 1));
        assert_eq!(freed, 0);
        return;
    }
    let dir = std::env::temp_dir().join(format!("bko-recovery-memory-{}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["the_command_frees_no_words", "--exact", "--nocapture"])
        .env(OUT, dir.join("pw"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A byte that isn't UTF-8 in the last word.
    let typed = [GOOD.as_bytes(), b"\xff"].concat();
    child.stdin.take().unwrap().write_all(&typed).unwrap();
    let ran = child.wait_with_output().unwrap();
    // Whether or not it can be removed, what the child said is told below.
    let _ = std::fs::remove_dir(&dir);
    let [out, err] = [&ran.stdout, &ran.stderr].map(|b| String::from_utf8_lossy(b));
    // It judged them.
    assert!(out.contains(r#""problem":"unknown_words""#), "{out}{err}");
    assert!(ran.status.success(), "{out}{err}");
}
