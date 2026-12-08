//! The S1 plants' fixed reproducers (docs/design/ottergrind2.md §10): each
//! passes on the tree as it is and fails with its plant applied
//! (testvm/og2/plants/NAME.diff, through `overlay/apply.sh --plant`).
//! `plants/check-local.sh` runs each test both ways.  A fuzz job finding
//! the plant on its own, within its budget, is the farm's proof (OG2-13);
//! this proves the target's oracle sees it.

use og2_targets::device::Device;
use og2_targets::holt::devices::seed_input;
use og2_targets::{repo_root, run, seeds};

fn with_arm(arm: u8, b: &[u8]) -> Vec<u8> {
    let mut v = vec![arm];
    v.extend_from_slice(b);
    v
}

fn text_arm(name: &str, b: &[u8]) -> Vec<u8> {
    let a = og2_targets::holt::text::arm_of(name).unwrap_or_else(|| panic!("no text arm {name}"));
    with_arm(a, b)
}

fn sample(name: &str) -> Vec<u8> {
    let (_, _, p) = seeds::d9_samples(&repo_root()).into_iter().find(|s| s.0 == name).unwrap_or_else(|| panic!("no D9 sample {name}"));
    std::fs::read(p).unwrap()
}

fn pass(target: &str, data: &[u8]) {
    if let Err(f) = run(target, data) {
        panic!("{f}");
    }
}

/// s1-gpt-entry-size: gpt512 with its primary header's entry size 127
/// (the CRCs fixed, mode 1).  The plant takes it; the 128-byte entry
/// slice then panics.
#[test]
fn s1_gpt_entry_size() {
    let mut d = Device::decode(&sample("gpt512"));
    d.write(512 + 84, &127u32.to_le_bytes());
    pass("parttable", &seed_input(1, &d.encode()));
}

/// s1-json-depth: 200 000 `[`.  The plant drops the depth check; the
/// parser's recursion then overflows the stack (an abort).
#[test]
fn s1_json_depth() {
    pass("json", &vec![b'['; 200_000]);
}

/// ext4's sample cut to its first 3000 bytes (the superblock whole): a
/// read of it reaches the file's end inside its first 4 KiB block.
fn short_device() -> Vec<u8> {
    let d = Device::decode(&sample("ext4"));
    seed_input(0, &d.read(0, 3000))
}

/// s1-filesource-short-read: FileSource cuts a read that reaches the
/// file's end to whole 4 KiB blocks; MemSource doesn't (mem-file).
#[test]
fn s1_filesource_short_read() {
    pass("probe", &short_device());
}

/// s1-shell-quote: a corpus dump with a top-level string ending in `'`;
/// the plant leaves that quote open (the quoting invariant).
#[test]
fn s1_shell_quote() {
    let (_, dump) = seeds::corpus(&repo_root()).into_iter().next().expect("a corpus dump");
    let t = String::from_utf8(dump).unwrap();
    let i = t.find('{').unwrap();
    let t = format!("{}{{\"og2_note\": \"it'\", {}", &t[..i], &t[i + 1..]);
    pass("layout", t.as_bytes());
}

/// s1-mountinfo: a mount point whose last bytes are an octal escape
/// (`unescape`, under `parse_mountinfo`); the plant reads the byte after
/// it.
#[test]
fn s1_mountinfo() {
    pass("text", &text_arm("mounts::parse_mountinfo", b"22 1 8:1 / /mnt/a\\040 rw - ext4 /dev/sda1 rw\n"));
}

/// s1-holt-overlay-udev: an empty `S:` line in a udev database file
/// (`blockdev::parse_udev`, private: the overlay's).
#[test]
#[cfg(feature = "overlay")]
fn s1_holt_overlay_udev() {
    pass("text", &text_arm("blockdev::parse_udev*", b"E:ID_FS_TYPE=ext4\nS:\n"));
}

/// s1-secrets: `password=SECRET` ending the text, no newline (arm 0, cut
/// 0, ending 4); the plant skips it.
#[test]
fn s1_secrets() {
    pass("secrets", &with_arm(0, b"\x00\x04x"));
}

/// s1-rescue-esc: an OSC sequence (ESC ]) through `Clean`; the plant
/// lets its ESC through.
#[test]
fn s1_rescue_esc() {
    pass("text_secrets", &with_arm(0, b"\x40a\x1b]0;title\x07b\n"));
}

/// s1-rescue-overlay: an events tail that isn't the whole file and has no
/// newline (`restore::scan_tail`, private: the overlay's).
#[test]
#[cfg(feature = "overlay")]
fn s1_rescue_overlay() {
    pass("repo_restore", &with_arm(3, b"\x00{\"event\":\"end\"}"));
}
