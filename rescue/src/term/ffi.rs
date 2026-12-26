//! The C functions and constants bko-rescue uses, in four families: Linux,
//! the four BSDs, illumos and Haiku.  Values are the libc crate's, and
//! Haiku's are from R1/beta6's own headers (the libc crate's are older).
//! The header test (`bko-rescue --abi` and `abi/check.sh`) compares every
//! one of them with the C headers of the system it runs on.
//!
//! And macOS, for development only (the tests, the pty runs and `--demo`
//! on the Mac): never a rescue platform, never built for an image.  Its
//! values are the macOS SDK's (sys/termios.h, sys/ttycom.h, sys/poll.h,
//! sys/statvfs.h), checked by the same header test on the Mac.
//!
//! All of bko-rescue's unsafe code is in this file, in small safe wrappers.

use std::ffi::{c_char, c_int, c_short, CStr};
use std::fs::File;
use std::io;
use std::mem::{offset_of, size_of, ManuallyDrop};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicI32, Ordering};

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly",
    target_os = "illumos",
    target_os = "haiku",
    target_os = "macos"
)))]
compile_error!(
    "bko-rescue builds for Linux, FreeBSD, NetBSD, OpenBSD, DragonFly, illumos and Haiku only (and macOS, for development only: never a rescue platform)"
);

/// Linux, glibc's layout (the same on x86_64 and aarch64; musl's agrees).
#[cfg(target_os = "linux")]
mod sys {
    use std::ffi::{c_int, c_ulong};
    pub const OS: &str = "linux";
    pub type Tcflag = u32;
    pub type Speed = u32;
    pub const NCCS: usize = 32;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Termios {
        pub c_iflag: Tcflag,
        pub c_oflag: Tcflag,
        pub c_cflag: Tcflag,
        pub c_lflag: Tcflag,
        pub c_line: u8,
        pub c_cc: [u8; NCCS],
        pub c_ispeed: Speed,
        pub c_ospeed: Speed,
    }
    pub const TCSANOW: c_int = 0;
    pub const TCSADRAIN: c_int = 1;
    pub const BRKINT: Tcflag = 0o2;
    pub const INPCK: Tcflag = 0o20;
    pub const ISTRIP: Tcflag = 0o40;
    pub const INLCR: Tcflag = 0o100;
    pub const IGNCR: Tcflag = 0o200;
    pub const ICRNL: Tcflag = 0o400;
    pub const IXON: Tcflag = 0o2000;
    pub const ISIG: Tcflag = 0o1;
    pub const ICANON: Tcflag = 0o2;
    pub const ECHO: Tcflag = 0o10;
    pub const ECHONL: Tcflag = 0o100;
    pub const IEXTEN: Tcflag = 0o100000;
    pub const VTIME: usize = 5;
    pub const VMIN: usize = 6;
    /// The line's speed in c_cflag, as the kernel codes it (B9600 is
    /// 0o15, B115200 0o10002); BOTHER: the speed is in c_ospeed.
    pub const CBAUD: Tcflag = 0o10017;
    pub const BOTHER: Tcflag = 0o10000;
    pub type Req = c_ulong;
    pub const REQ_C: &str = "unsigned long";
    pub const TIOCGWINSZ: Req = 0x5413;
    pub type Nfds = c_ulong;
}

/// FreeBSD, NetBSD, OpenBSD and DragonFly: 4.4BSD's termios, the same on
/// all four (OpenBSD's speeds are `int`, the others' `unsigned int`).
#[cfg(any(
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
mod sys {
    use std::ffi::{c_int, c_uint, c_ulong};
    #[cfg(target_os = "freebsd")]
    pub const OS: &str = "freebsd";
    #[cfg(target_os = "netbsd")]
    pub const OS: &str = "netbsd";
    #[cfg(target_os = "openbsd")]
    pub const OS: &str = "openbsd";
    #[cfg(target_os = "dragonfly")]
    pub const OS: &str = "dragonfly";
    pub type Tcflag = u32;
    pub type Speed = u32;
    pub const NCCS: usize = 20;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Termios {
        pub c_iflag: Tcflag,
        pub c_oflag: Tcflag,
        pub c_cflag: Tcflag,
        pub c_lflag: Tcflag,
        pub c_cc: [u8; NCCS],
        pub c_ispeed: Speed,
        pub c_ospeed: Speed,
    }
    pub const TCSANOW: c_int = 0;
    pub const TCSADRAIN: c_int = 1;
    pub const BRKINT: Tcflag = 0x2;
    pub const INPCK: Tcflag = 0x10;
    pub const ISTRIP: Tcflag = 0x20;
    pub const INLCR: Tcflag = 0x40;
    pub const IGNCR: Tcflag = 0x80;
    pub const ICRNL: Tcflag = 0x100;
    pub const IXON: Tcflag = 0x200;
    pub const ECHO: Tcflag = 0x8;
    pub const ECHONL: Tcflag = 0x10;
    pub const ISIG: Tcflag = 0x80;
    pub const ICANON: Tcflag = 0x100;
    pub const IEXTEN: Tcflag = 0x400;
    /// A status bit, not a setting: 4.4BSD's tty code sets it whenever a
    /// tcsetattr turns ICANON back on, and the next read clears it (RT3).
    pub const PENDIN: Tcflag = 0x2000_0000;
    pub const VMIN: usize = 16;
    pub const VTIME: usize = 17;
    pub type Req = c_ulong;
    pub const REQ_C: &str = "unsigned long";
    pub const TIOCGWINSZ: Req = 0x40087468;
    /// wscons's display type, `_IOR('W', 64, u_int)` (dev/wscons/wsconsio.h),
    /// and the two types that are VGA text.
    #[cfg(target_os = "openbsd")]
    pub const WSDISPLAYIO_GTYPE: Req = 0x4004_5740;
    #[cfg(target_os = "openbsd")]
    pub const WSDISPLAY_TYPE_ISAVGA: u32 = 7;
    #[cfg(target_os = "openbsd")]
    pub const WSDISPLAY_TYPE_PCIVGA: u32 = 8;
    pub type Nfds = c_uint;
}

/// macOS (development only): 4.4BSD's termios, as the BSDs', but with
/// `unsigned long` flags and speeds, so 8 bytes each and the struct 72
/// (c_cc at 32, 4 bytes of padding after it); nfds_t is `unsigned int`.
#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::{c_int, c_uint, c_ulong};
    pub const OS: &str = "macos";
    pub type Tcflag = c_ulong;
    pub type Speed = c_ulong;
    pub const NCCS: usize = 20;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Termios {
        pub c_iflag: Tcflag,
        pub c_oflag: Tcflag,
        pub c_cflag: Tcflag,
        pub c_lflag: Tcflag,
        pub c_cc: [u8; NCCS],
        pub c_ispeed: Speed,
        pub c_ospeed: Speed,
    }
    pub const TCSANOW: c_int = 0;
    pub const TCSADRAIN: c_int = 1;
    pub const BRKINT: Tcflag = 0x2;
    pub const INPCK: Tcflag = 0x10;
    pub const ISTRIP: Tcflag = 0x20;
    pub const INLCR: Tcflag = 0x40;
    pub const IGNCR: Tcflag = 0x80;
    pub const ICRNL: Tcflag = 0x100;
    pub const IXON: Tcflag = 0x200;
    pub const ECHO: Tcflag = 0x8;
    pub const ECHONL: Tcflag = 0x10;
    pub const ISIG: Tcflag = 0x80;
    pub const ICANON: Tcflag = 0x100;
    pub const IEXTEN: Tcflag = 0x400;
    /// As on the BSDs: XNU's tty code sets it when ICANON comes back on.
    pub const PENDIN: Tcflag = 0x2000_0000;
    pub const VMIN: usize = 16;
    pub const VTIME: usize = 17;
    pub type Req = c_ulong;
    pub const REQ_C: &str = "unsigned long";
    pub const TIOCGWINSZ: Req = 0x40087468;
    pub type Nfds = c_uint;
}

/// illumos: SysV's termios, no speed fields, and TCSA* are ioctl numbers.
#[cfg(target_os = "illumos")]
mod sys {
    use std::ffi::{c_int, c_ulong};
    pub const OS: &str = "illumos";
    pub type Tcflag = u32;
    pub type Speed = u32;
    pub const NCCS: usize = 19;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Termios {
        pub c_iflag: Tcflag,
        pub c_oflag: Tcflag,
        pub c_cflag: Tcflag,
        pub c_lflag: Tcflag,
        pub c_cc: [u8; NCCS],
    }
    pub const TCSANOW: c_int = 0x540E;
    pub const TCSADRAIN: c_int = 0x540F;
    pub const BRKINT: Tcflag = 0o2;
    pub const INPCK: Tcflag = 0o20;
    pub const ISTRIP: Tcflag = 0o40;
    pub const INLCR: Tcflag = 0o100;
    pub const IGNCR: Tcflag = 0o200;
    pub const ICRNL: Tcflag = 0o400;
    pub const IXON: Tcflag = 0o2000;
    pub const ISIG: Tcflag = 0o1;
    pub const ICANON: Tcflag = 0o2;
    pub const ECHO: Tcflag = 0o10;
    pub const ECHONL: Tcflag = 0o100;
    pub const IEXTEN: Tcflag = 0o100000;
    pub const VMIN: usize = 4;
    pub const VTIME: usize = 5;
    /// The line's speed in c_cflag: CBAUD's code, 16 more with CBAUDEXT
    /// (B115200 is 18).
    pub const CBAUD: Tcflag = 0o17;
    pub const CBAUDEXT: Tcflag = 0o1000_0000;
    pub const B115200: Tcflag = 18;
    pub type Req = c_int;
    pub const REQ_C: &str = "int";
    pub const TIOCGWINSZ: Req = 0x5468;
    pub type Nfds = c_ulong;
}

/// Haiku R1/beta6: 16-bit flags, each speed split in two 16-bit halves
/// between them, then `c_line`, two bytes of padding and 11 control chars.
#[cfg(target_os = "haiku")]
mod sys {
    use std::ffi::{c_int, c_ulong};
    pub const OS: &str = "haiku";
    pub type Tcflag = u16;
    pub type Speed = u32;
    pub const NCCS: usize = 11;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Termios {
        pub c_iflag: Tcflag,
        pub c_ispeed: Tcflag,
        pub c_oflag: Tcflag,
        pub c_ospeed: Tcflag,
        pub c_cflag: Tcflag,
        pub c_ispeed_high: Tcflag,
        pub c_lflag: Tcflag,
        pub c_ospeed_high: Tcflag,
        pub c_line: u8,
        pub _padding: u8,
        pub _padding2: u8,
        pub c_cc: [u8; NCCS],
    }
    pub const TCSANOW: c_int = 0x01;
    pub const TCSADRAIN: c_int = 0x02;
    pub const BRKINT: Tcflag = 0x02;
    pub const INPCK: Tcflag = 0x10;
    pub const ISTRIP: Tcflag = 0x20;
    pub const INLCR: Tcflag = 0x40;
    pub const IGNCR: Tcflag = 0x80;
    pub const ICRNL: Tcflag = 0x100;
    pub const IXON: Tcflag = 0x400;
    pub const ISIG: Tcflag = 0x01;
    pub const ICANON: Tcflag = 0x02;
    pub const ECHO: Tcflag = 0x08;
    pub const ECHONL: Tcflag = 0x40;
    pub const IEXTEN: Tcflag = 0x200;
    pub const VMIN: usize = 4;
    pub const VTIME: usize = 5;
    pub type Req = c_ulong;
    pub const REQ_C: &str = "unsigned long";
    pub const TIOCGWINSZ: Req = 0x8000 + 12;
    pub type Nfds = c_ulong;
}

pub use sys::*;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct WinSize {
    pub ws_row: u16,
    pub ws_col: u16,
    pub ws_xpixel: u16,
    pub ws_ypixel: u16,
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

const POLLIN: c_short = 1;
pub const SIGHUP: c_int = 1;
pub const SIGINT: c_int = 2;
pub const SIGQUIT: c_int = 3;
pub const SIGTERM: c_int = 15;
pub const SIGKILL: c_int = 9;
/// `pid_t`: an int in every family (the header test checks its size).
type Pid = c_int;
/// `SIG_DFL`, a null handler in every family.
const SIG_DFL: usize = 0;

/// statvfs (holt-json.md's open question 17: the room on the stick's
/// config partition before a bug report goes there).  Only `f_frsize` and
/// `f_bavail` are read, at each family's offsets, from a buffer bigger than
/// any family's struct (NetBSD's, with its three path names, is the
/// biggest, over 3 KiB).  Both fields are 8 bytes in every family (an
/// unsigned long and fsblkcnt_t, on 64-bit systems) but macOS, whose
/// fsblkcnt_t is 4 (STATVFS_BAVAIL_LEN); the header test checks the
/// offsets, the sizes and that the struct fits.
#[cfg(any(target_os = "linux", target_os = "openbsd", target_os = "dragonfly", target_os = "illumos", target_os = "haiku"))]
const STATVFS_AT: (usize, usize) = (8, 32);
/// FreeBSD's struct starts with the counts: f_bavail first, f_frsize after
/// the six counts, f_bsize and f_flag.
#[cfg(target_os = "freebsd")]
const STATVFS_AT: (usize, usize) = (64, 0);
/// NetBSD's starts with f_flag, f_bsize, then f_frsize; f_iosize and
/// f_blocks and f_bfree come before f_bavail.
#[cfg(target_os = "netbsd")]
const STATVFS_AT: (usize, usize) = (16, 48);
/// macOS: f_bsize, f_frsize, then the 4-byte counts f_blocks, f_bfree,
/// f_bavail.
#[cfg(target_os = "macos")]
const STATVFS_AT: (usize, usize) = (8, 24);
/// The bytes of `f_bavail`: fsblkcnt_t, an `unsigned int` on macOS.
#[cfg(target_os = "macos")]
const STATVFS_BAVAIL_LEN: usize = 4;
#[cfg(not(target_os = "macos"))]
const STATVFS_BAVAIL_LEN: usize = 8;
const STATVFS_BUF: usize = 8192;

/// What statvfs writes into: STATVFS_BUF bytes, 8-aligned.
#[repr(C, align(8))]
struct StatvfsBuf([u8; STATVFS_BUF]);

// SAFETY: each declaration matches the family's C prototype, as the header
// test checks in each build guest (sizes, offsets, constants, and the
// symbol names the C program imports).
unsafe extern "C" {
    fn tcgetattr(fd: c_int, t: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, when: c_int, t: *const Termios) -> c_int;
    #[cfg(not(target_os = "haiku"))]
    fn ioctl(fd: c_int, req: Req, ...) -> c_int;
    // Haiku's C `ioctl` is a macro over this function, with size 0 for
    // three arguments (unistd.h, R1/beta6).
    #[cfg(target_os = "haiku")]
    fn __ioctl(fd: c_int, req: Req, arg: *mut std::ffi::c_void, size: usize) -> c_int;
    fn poll(fds: *mut PollFd, n: Nfds, timeout: c_int) -> c_int;
    fn signal(sig: c_int, handler: usize) -> usize;
    fn raise(sig: c_int) -> c_int;
    fn kill(pid: Pid, sig: c_int) -> c_int;
    fn ttyname(fd: c_int) -> *mut c_char;
    fn setsid() -> Pid;
    fn getsid(pid: Pid) -> Pid;
    fn dup2(from: c_int, to: c_int) -> c_int;
    // NetBSD renames statvfs for each layout of its struct (10's f_mntfromlabel).
    #[cfg_attr(target_os = "netbsd", link_name = "__statvfs90")]
    fn statvfs(path: *const c_char, buf: *mut StatvfsBuf) -> c_int;
}

#[cfg(not(target_os = "netbsd"))]
const STATVFS_LINK: &str = "statvfs";
#[cfg(target_os = "netbsd")]
const STATVFS_LINK: &str = "__statvfs90";

#[cfg(not(target_os = "haiku"))]
const IOCTL_LINK: &str = "ioctl";
#[cfg(target_os = "haiku")]
const IOCTL_LINK: &str = "__ioctl";

/// The names the functions above link to, for the header test.
const SYMS: &[(&str, &str)] = &[
    ("tcgetattr", "tcgetattr"),
    ("tcsetattr", "tcsetattr"),
    ("ioctl", IOCTL_LINK),
    ("poll", "poll"),
    ("signal", "signal"),
    ("raise", "raise"),
    ("kill", "kill"),
    ("ttyname", "ttyname"),
    ("setsid", "setsid"),
    ("getsid", "getsid"),
    ("statvfs", STATVFS_LINK),
    ("dup2", "dup2"),
];

/// Spare bytes after our termios, so a system struct bigger than ours
/// can't overrun what tcgetattr writes into.
pub const SPARE: usize = 128;

/// A termios as tcgetattr fills it, with room to spare.  Settings are only
/// ever changed in a copy of one read from the terminal.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TermiosBuf {
    pub t: Termios,
    pub spare: [u8; SPARE],
}

impl TermiosBuf {
    pub fn new(fill: u8) -> TermiosBuf {
        TermiosBuf { t: Termios::default(), spare: [fill; SPARE] }
    }

    /// Every field by name, for comparing two settings.
    // tcflag_t and speed_t are u64 on macOS, so u64::from is no conversion there.
    #[cfg_attr(target_os = "macos", allow(clippy::useless_conversion))]
    pub fn fields(&self) -> Vec<(String, u64)> {
        let t = &self.t;
        let mut v = vec![
            ("c_iflag".to_string(), u64::from(t.c_iflag)),
            ("c_oflag".to_string(), u64::from(t.c_oflag)),
            ("c_cflag".to_string(), u64::from(t.c_cflag)),
            ("c_lflag".to_string(), u64::from(t.c_lflag)),
        ];
        #[cfg(any(target_os = "linux", target_os = "haiku"))]
        v.push(("c_line".to_string(), u64::from(t.c_line)));
        #[cfg(not(target_os = "illumos"))]
        {
            v.push(("c_ispeed".to_string(), u64::from(t.c_ispeed)));
            v.push(("c_ospeed".to_string(), u64::from(t.c_ospeed)));
        }
        #[cfg(target_os = "haiku")]
        {
            v.push(("c_ispeed_high".to_string(), u64::from(t.c_ispeed_high)));
            v.push(("c_ospeed_high".to_string(), u64::from(t.c_ospeed_high)));
        }
        for (i, c) in t.c_cc.iter().enumerate() {
            v.push((format!("c_cc[{i}]"), u64::from(*c)));
        }
        v
    }
}

fn check(rc: c_int) -> io::Result<()> {
    if rc == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// tcgetattr into `buf`.
pub fn get_attr(fd: c_int, buf: &mut TermiosBuf) -> io::Result<()> {
    // The pointer is made from the whole buffer, not from `buf.t`, so it
    // covers the spare bytes too.  TermiosBuf is repr(C) with `t` first,
    // so it is the same address.
    let p = (buf as *mut TermiosBuf).cast::<Termios>();
    // SAFETY: p points at a valid, writable TermiosBuf: our struct plus
    // SPARE bytes, more than any family's struct termios, and p may reach
    // all of it.
    check(unsafe { tcgetattr(fd, p) })
}

/// tcsetattr from `buf`; `when` is TCSANOW or TCSADRAIN.
pub fn set_attr(fd: c_int, when: c_int, buf: &TermiosBuf) -> io::Result<()> {
    // From the whole buffer, as in get_attr.
    let p = (buf as *const TermiosBuf).cast::<Termios>();
    // SAFETY: p points at a termios read by tcgetattr (and edited only in
    // its named fields), followed by the spare bytes that read filled in
    // too, and p may reach all of them.
    check(unsafe { tcsetattr(fd, when, p) })
}

/// The speeds SysV's codes 0 to 15 stand for (B0 to B38400), the same on
/// Linux and illumos.
#[cfg(any(target_os = "linux", target_os = "illumos"))]
const BAUD_CODES: [u32; 16] = [0, 50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400];

/// The output speed of fd's line, in baud, as tcgetattr has it; None when
/// it can't be told: not a terminal, a speed of 0, a code not in the
/// table, or Haiku, whose serial console is a pseudo-terminal on-serial.py
/// bridges (no speed of its own).
pub fn out_baud(fd: c_int) -> Option<u32> {
    let mut b = TermiosBuf::new(0);
    get_attr(fd, &mut b).ok()?;
    baud_of(&b.t).filter(|&s| s > 0)
}

/// The 4.4BSD families and macOS keep the speed itself in c_ospeed.
#[cfg(any(
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly",
    target_os = "macos"
))]
fn baud_of(t: &Termios) -> Option<u32> {
    u32::try_from(t.c_ospeed).ok()
}

/// Linux: the kernel's code in c_cflag (glibc's c_ospeed held the code
/// until 2.42, and the speed since); BOTHER, or no code there, is
/// c_ospeed's speed, unknown when c_ospeed is BOTHER itself (a glibc
/// before 2.42: the code, not the speed).
#[cfg(target_os = "linux")]
fn baud_of(t: &Termios) -> Option<u32> {
    const HIGH: [u32; 15] = [
        57600, 115200, 230400, 460800, 500000, 576000, 921600, 1000000, 1152000, 1500000, 2000000, 2500000,
        3000000, 3500000, 4000000,
    ];
    let code = t.c_cflag & CBAUD;
    match code {
        1..=15 => Some(BAUD_CODES[code as usize]),
        0 | BOTHER => Some(t.c_ospeed).filter(|&s| s > 15 && s != BOTHER),
        _ => HIGH.get((code - BOTHER - 1) as usize).copied(),
    }
}

/// illumos: CBAUD's code in c_cflag, and CBAUDEXT for the speeds past
/// B38400.
#[cfg(target_os = "illumos")]
fn baud_of(t: &Termios) -> Option<u32> {
    const EXT: [u32; 16] = [
        57600, 76800, 115200, 153600, 230400, 307200, 460800, 921600, 1000000, 1152000, 1500000, 2000000,
        2500000, 3000000, 3500000, 4000000,
    ];
    let code = (t.c_cflag & CBAUD) as usize;
    if t.c_cflag & CBAUDEXT != 0 {
        EXT.get(code).copied()
    } else {
        Some(BAUD_CODES[code])
    }
}

#[cfg(target_os = "haiku")]
fn baud_of(_t: &Termios) -> Option<u32> {
    None
}

/// The window size, TIOCGWINSZ.
pub fn win_size(fd: c_int) -> io::Result<WinSize> {
    let mut ws = WinSize::default();
    check(winsize_ioctl(fd, &mut ws))?;
    Ok(ws)
}

#[cfg(not(target_os = "haiku"))]
fn winsize_ioctl(fd: c_int, ws: &mut WinSize) -> c_int {
    // SAFETY: TIOCGWINSZ writes one struct winsize (four unsigned shorts)
    // through the pointer, which points at a WinSize of that layout.
    unsafe { ioctl(fd, TIOCGWINSZ, ws as *mut WinSize) }
}

#[cfg(target_os = "haiku")]
fn winsize_ioctl(fd: c_int, ws: &mut WinSize) -> c_int {
    // SAFETY: as above; size 0 is what Haiku's ioctl macro passes for
    // three arguments.
    unsafe { __ioctl(fd, TIOCGWINSZ, (ws as *mut WinSize).cast(), 0) }
}

/// The lflag bits the kernel sets by itself, which a check of settings
/// put back has to leave out: PENDIN on the BSDs (and macOS), nothing
/// elsewhere.
#[cfg(any(
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly",
    target_os = "macos"
))]
pub const KERNEL_LFLAG: Tcflag = PENDIN;
#[cfg(not(any(
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly",
    target_os = "macos"
)))]
pub const KERNEL_LFLAG: Tcflag = 0;

/// Whether `fd` is a screen in VGA text mode (true) or on a framebuffer
/// (false), where the platform can tell; None where it can't, or `fd`
/// isn't a screen.  Only OpenBSD's wscons needs it (RT3: its framebuffer
/// font has no DEC line glyphs).
#[cfg(target_os = "openbsd")]
pub fn vga_text(fd: c_int) -> Option<bool> {
    let mut t: u32 = 0;
    // SAFETY: WSDISPLAYIO_GTYPE writes one u_int through the pointer,
    // which points at a u32; on a tty that isn't a wsdisplay it fails
    // with ENOTTY and writes nothing.
    let rc = unsafe { ioctl(fd, WSDISPLAYIO_GTYPE, &mut t as *mut u32) };
    (rc == 0).then_some(t == WSDISPLAY_TYPE_PCIVGA || t == WSDISPLAY_TYPE_ISAVGA)
}

#[cfg(not(target_os = "openbsd"))]
pub fn vga_text(_fd: c_int) -> Option<bool> {
    None
}

/// Wait up to `timeout_ms` for `fd` to be readable (or hung up).  An
/// interrupting signal is an `Interrupted` error.
pub fn poll_in(fd: c_int, timeout_ms: c_int) -> io::Result<bool> {
    let mut p = PollFd { fd, events: POLLIN, revents: 0 };
    // SAFETY: one valid pollfd, and n is 1.
    let rc = unsafe { poll(&mut p, 1, timeout_ms) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(rc > 0 && p.revents != 0)
}

/// The terminal's name, without `/dev/`: `tty1`, `pts/3`, `ttyC0`.
pub fn tty_name(fd: c_int) -> Option<String> {
    // SAFETY: ttyname returns NULL or a NUL-terminated string in a static
    // buffer; we copy it at once, and only the main thread calls this.
    let p = unsafe { ttyname(fd) };
    if p.is_null() {
        return None;
    }
    // SAFETY: p is non-NULL and NUL-terminated (above).
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    Some(s.strip_prefix("/dev/").unwrap_or(&s).to_string())
}

static SIGNALLED: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: c_int) {
    // An atomic store is all a handler may safely do here, and on illumos
    // signal() too.
    SIGNALLED.store(sig, Ordering::SeqCst);
    rearm(sig);
}

/// illumos's signal() is SysV's: the handler goes back to SIG_DFL before
/// it runs, so a second SIGTERM in the cleanup would kill us with the
/// terminal still raw.  Set it again at once.  The others keep it.
#[cfg(target_os = "illumos")]
fn rearm(sig: c_int) {
    let h = on_signal as extern "C" fn(c_int) as usize;
    // SAFETY: signal() is async-signal-safe (POSIX), and on_signal is an
    // extern "C" fn(int) that only does an atomic store and this.
    unsafe { signal(sig, h) };
}

#[cfg(not(target_os = "illumos"))]
fn rearm(_sig: c_int) {}

/// These signals only set a flag, read by `take_signal`.  poll then
/// returns early with EINTR.  False if one couldn't be caught.
pub fn catch(sigs: &[c_int]) -> bool {
    let h = on_signal as extern "C" fn(c_int) as usize;
    let mut ok = true;
    for &sig in sigs {
        // SAFETY: on_signal is an extern "C" fn(int) that only does an
        // atomic store, which is async-signal-safe.
        ok &= unsafe { signal(sig, h) } != usize::MAX;
    }
    ok
}

/// These signals back to their default action.
pub fn default(sigs: &[c_int]) {
    for &sig in sigs {
        // SAFETY: SIG_DFL is a valid handler for any catchable signal.
        unsafe { signal(sig, SIG_DFL) };
    }
}

/// A signal that came and wasn't taken yet, raised again now that its
/// action is the default, so it ends the program as it would have.
pub fn raise_pending() {
    if let Some(sig) = take_signal() {
        // SAFETY: raise() takes any signal number; this is one we caught.
        unsafe { raise(sig) };
    }
}

/// SIGHUP and SIGTERM only set a flag (`catch`).
pub fn catch_hup_term() -> bool {
    catch(&[SIGHUP, SIGTERM])
}

/// SIGHUP and SIGTERM back to their default action, once the terminal is
/// back: nothing reads the flag after the full-screen part, and a caught
/// signal would be lost.  A signal that came and wasn't taken yet is
/// raised again, so it ends the program as it would have.  One the
/// caller took (`Event::Signal`) is the caller's: it exits with 128 + it.
pub fn default_hup_term() {
    default(&[SIGHUP, SIGTERM]);
    raise_pending();
}

/// `sig` to every process in the group `pgid` (a child started as a
/// group of its own: what it started goes too).  Never our own group or
/// every process: a `pgid` of 0 or 1, or one that isn't a pid, does
/// nothing.  Whether the signal went.
pub fn kill_group(pgid: u32, sig: c_int) -> bool {
    let Ok(p) = Pid::try_from(pgid) else { return false };
    if p <= 1 {
        return false;
    }
    // SAFETY: kill() takes any pid and signal; -p names only the group p,
    // which is above 1, so neither ours (0) nor every process (-1).
    unsafe { kill(-p, sig) == 0 }
}

/// `sig` to the one process `pid` (bko-holt load, as its lock names it:
/// holt-json.md, J7), never a group: a `pid` of 0 or 1, our own, or one
/// that isn't a pid does nothing.  Whether the signal went.
pub fn signal_pid(pid: u32, sig: c_int) -> bool {
    let Ok(p) = Pid::try_from(pid) else { return false };
    if p <= 1 || pid == std::process::id() {
        return false;
    }
    // SAFETY: kill() takes any pid and signal; p is above 1, so it names
    // one process, neither a group nor every process.
    unsafe { kill(p, sig) == 0 }
}

/// The child of a `Command` starts a session of its own (setsid), so it
/// has no controlling terminal and no one signals it but by its pid: a
/// detached `bko-holt load`, and a dry run's direct child (holt-json.md,
/// "Standard input, output and error").  Not with `process_group`, whose
/// setpgid would make it a group leader, which setsid refuses.
pub fn new_session(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: the closure runs in the child between fork and exec, and
    // calls only setsid(), which is async-signal-safe (POSIX), and reads
    // errno through last_os_error, which allocates nothing.
    unsafe {
        cmd.pre_exec(|| if setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
}

/// Whether this process leads its session (getsid(0) is its own pid):
/// then its exit is its terminal's hang-up, and on the BSDs and macOS a
/// revoke of it (`tty::drain_if_leader`).
pub fn session_leader() -> bool {
    // SAFETY: getsid() takes any pid; 0 is the caller, which always exists.
    let sid = unsafe { getsid(0) };
    sid != -1 && u32::try_from(sid).ok() == Some(std::process::id())
}

/// `to` made a copy of `from` (dup2), closing what `to` was: `--ui=pipe`
/// puts /dev/null on fd 0 and stderr on fd 1 once the protocol has fds
/// of its own (pipe/wire.rs).  The copy isn't close-on-exec.
pub fn dup_onto(from: c_int, to: c_int) -> io::Result<()> {
    // SAFETY: dup2() takes any two ints; a bad fd is an EBADF error.
    check(unsafe { dup2(from, to) })
}

/// Whether a process (or a zombie) `pid` is there: kill(pid, 0).
pub fn exists(pid: u32) -> bool {
    match Pid::try_from(pid) {
        // SAFETY: signal 0 sends nothing; it only checks the pid.
        Ok(p) if p > 0 => unsafe { kill(p, 0) == 0 },
        _ => false,
    }
}

/// Whether a caught signal is waiting, without taking it.
pub fn signal_pending() -> bool {
    SIGNALLED.load(Ordering::SeqCst) != 0
}

/// The last signal caught, once.
pub fn take_signal() -> Option<c_int> {
    match SIGNALLED.swap(0, Ordering::SeqCst) {
        0 => None,
        s => Some(s),
    }
}

/// The room on the file system `path` is on, as statvfs gives it: the
/// bytes free to us (`f_bavail` times `f_frsize`) and the fragment size
/// (`f_frsize`: on FAT, the cluster).  An error when it can't be read: on a
/// 32-bit system, whose fields are 4 bytes, not the 8 read here (none is
/// built; its header test would fail first).
pub fn free_room(path: &std::path::Path) -> io::Result<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt as _;
    if cfg!(not(target_pointer_width = "64")) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut b = Box::new(StatvfsBuf([0; STATVFS_BUF]));
    // SAFETY: c is NUL-terminated; b is STATVFS_BUF writable bytes, more
    // than the family's struct statvfs (the header test checks it fits).
    check(unsafe { statvfs(c.as_ptr(), &mut *b) })?;
    let (fr, av) = STATVFS_AT;
    let word = |at: usize| u64::from_ne_bytes(b.0[at..at + 8].try_into().unwrap_or([0; 8]));
    let bavail = if STATVFS_BAVAIL_LEN == 4 {
        u64::from(u32::from_ne_bytes(b.0[av..av + 4].try_into().unwrap_or([0; 4])))
    } else {
        word(av)
    };
    room_of(word(fr), bavail)
}

/// The room from statvfs's `f_frsize` and `f_bavail`.  A 0 fragment size
/// says nothing: an error, the room unread.  A count over i64::MAX is a
/// negative one cast (OpenBSD's statfs count is signed, below 0 on an FFS
/// past its reserve; never on FAT): no room for us.
fn room_of(frsize: u64, bavail: u64) -> io::Result<(u64, u64)> {
    if frsize == 0 {
        return Err(io::Error::other("statvfs gave no fragment size"));
    }
    let bavail = if bavail > i64::MAX as u64 { 0 } else { bavail };
    Ok((bavail.saturating_mul(frsize), frsize))
}

/// Standard input as a File, read directly (std's stdin buffers, which
/// would hide bytes from poll).  It is never closed.
pub fn stdin_file() -> ManuallyDrop<File> {
    // SAFETY: fd 0 stays open for the whole program, and ManuallyDrop
    // means this File never closes it.
    ManuallyDrop::new(unsafe { File::from_raw_fd(0) })
}

/// `bko-rescue --abi`: our view of the C ABI, one fact a line, in the order
/// abi/abi.c prints the system's.  `sym` lines come last; the C side has
/// none (abi/check.sh finds them with nm).
// tcflag_t and speed_t are u64 on macOS, so u64::from is no conversion there.
#[cfg_attr(target_os = "macos", allow(clippy::useless_conversion))]
pub fn abi_lines() -> Vec<String> {
    let mut v = Vec::new();
    let mut size = |name: &str, n: usize| v.push(format!("size {name} {n}"));
    size("pointer", size_of::<usize>());
    size("tcflag_t", size_of::<Tcflag>());
    size("cc_t", 1);
    size("speed_t", size_of::<Speed>());
    size("termios", size_of::<Termios>());
    let off = |f: &str, n: usize| format!("offset termios.{f} {n}");
    v.push(off("c_iflag", offset_of!(Termios, c_iflag)));
    v.push(off("c_oflag", offset_of!(Termios, c_oflag)));
    v.push(off("c_cflag", offset_of!(Termios, c_cflag)));
    v.push(off("c_lflag", offset_of!(Termios, c_lflag)));
    #[cfg(any(target_os = "linux", target_os = "haiku"))]
    v.push(off("c_line", offset_of!(Termios, c_line)));
    v.push(off("c_cc", offset_of!(Termios, c_cc)));
    #[cfg(not(target_os = "illumos"))]
    {
        v.push(off("c_ispeed", offset_of!(Termios, c_ispeed)));
        v.push(off("c_ospeed", offset_of!(Termios, c_ospeed)));
    }
    #[cfg(target_os = "haiku")]
    {
        v.push(off("c_ispeed_high", offset_of!(Termios, c_ispeed_high)));
        v.push(off("c_ospeed_high", offset_of!(Termios, c_ospeed_high)));
    }
    let mut konst = |name: &str, n: u64| v.push(format!("const {name} {n:#x}"));
    konst("NCCS", NCCS as u64);
    konst("TCSANOW", TCSANOW as u64);
    konst("TCSADRAIN", TCSADRAIN as u64);
    for (n, f) in [
        ("BRKINT", BRKINT),
        ("ICRNL", ICRNL),
        ("INLCR", INLCR),
        ("IGNCR", IGNCR),
        ("ISTRIP", ISTRIP),
        ("INPCK", INPCK),
        ("IXON", IXON),
        ("ICANON", ICANON),
        ("ECHO", ECHO),
        ("ECHONL", ECHONL),
        ("ISIG", ISIG),
        ("IEXTEN", IEXTEN),
    ] {
        konst(n, u64::from(f));
    }
    #[cfg(any(
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly",
        target_os = "macos"
    ))]
    konst("PENDIN", u64::from(PENDIN));
    konst("VMIN", VMIN as u64);
    konst("VTIME", VTIME as u64);
    konst("TIOCGWINSZ", TIOCGWINSZ as u64);
    #[cfg(any(target_os = "linux", target_os = "illumos"))]
    konst("CBAUD", u64::from(CBAUD));
    #[cfg(target_os = "illumos")]
    {
        konst("CBAUDEXT", u64::from(CBAUDEXT));
        konst("B115200", u64::from(B115200));
    }
    #[cfg(target_os = "openbsd")]
    {
        konst("WSDISPLAYIO_GTYPE", WSDISPLAYIO_GTYPE as u64);
        konst("WSDISPLAY_TYPE_ISAVGA", u64::from(WSDISPLAY_TYPE_ISAVGA));
        konst("WSDISPLAY_TYPE_PCIVGA", u64::from(WSDISPLAY_TYPE_PCIVGA));
    }
    v.push(format!("type ioctl.request {REQ_C}"));
    v.push(format!("size winsize {}", size_of::<WinSize>()));
    v.push(format!("offset winsize.ws_row {}", offset_of!(WinSize, ws_row)));
    v.push(format!("offset winsize.ws_col {}", offset_of!(WinSize, ws_col)));
    v.push(format!("offset winsize.ws_xpixel {}", offset_of!(WinSize, ws_xpixel)));
    v.push(format!("offset winsize.ws_ypixel {}", offset_of!(WinSize, ws_ypixel)));
    v.push(format!("size nfds_t {}", size_of::<Nfds>()));
    v.push(format!("size pollfd {}", size_of::<PollFd>()));
    v.push(format!("offset pollfd.fd {}", offset_of!(PollFd, fd)));
    v.push(format!("offset pollfd.events {}", offset_of!(PollFd, events)));
    v.push(format!("offset pollfd.revents {}", offset_of!(PollFd, revents)));
    v.push(format!("const POLLIN {:#x}", POLLIN));
    v.push(format!("const SIGHUP {:#x}", SIGHUP));
    v.push(format!("const SIGINT {:#x}", SIGINT));
    v.push(format!("const SIGQUIT {:#x}", SIGQUIT));
    v.push(format!("const SIGTERM {:#x}", SIGTERM));
    v.push(format!("const SIGKILL {:#x}", SIGKILL));
    v.push(format!("size pid_t {}", size_of::<Pid>()));
    v.push(format!("const SIG_DFL {:#x}", SIG_DFL));
    v.push(format!("offset statvfs.f_frsize {}", STATVFS_AT.0));
    v.push(format!("offset statvfs.f_bavail {}", STATVFS_AT.1));
    v.push("size statvfs.f_frsize 8".to_string());
    v.push(format!("size statvfs.f_bavail {STATVFS_BAVAIL_LEN}"));
    v.push(format!("room statvfs {STATVFS_BUF}"));
    for (f, link) in SYMS {
        v.push(format!("sym {f} {link}"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A BOTHER line: c_ospeed's speed (glibc 2.42 on), unknown when it
    /// holds the code BOTHER itself (glibc before 2.42), never 4096 baud.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_bother_line_without_its_speed_is_unknown() {
        let t = |cflag, ospeed| Termios { c_cflag: cflag, c_ospeed: ospeed, ..Termios::default() };
        assert_eq!(baud_of(&t(BOTHER, BOTHER)), None);
        assert_eq!(baud_of(&t(BOTHER, 250000)), Some(250000));
        assert_eq!(baud_of(&t(0o15, 0o15)), Some(9600));
        assert_eq!(baud_of(&t(0o10002, 0o10002)), Some(115200));
    }

    #[test]
    fn abi_lines_are_unique_and_end_in_syms() {
        let v = abi_lines();
        let mut keys: Vec<String> =
            v.iter().map(|l| l.rsplit_once(' ').map(|(k, _)| k).unwrap_or(l).to_string()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), v.len());
        assert!(v.iter().skip_while(|l| !l.starts_with("sym ")).all(|l| l.starts_with("sym ")));
        assert_eq!(v.iter().filter(|l| l.starts_with("sym ")).count(), 12);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_values_as_the_plan_expects() {
        let v = abi_lines();
        for want in [
            "size termios 60",
            "offset termios.c_lflag 12",
            "offset termios.c_cc 17",
            "const TIOCGWINSZ 0x5413",
            "size nfds_t 8",
            "size pollfd 8",
            "type ioctl.request unsigned long",
        ] {
            assert!(v.iter().any(|l| l == want), "{want}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_values_as_the_sdk_has_them() {
        let v = abi_lines();
        for want in [
            "size tcflag_t 8",
            "size termios 72",
            "offset termios.c_cc 32",
            "offset termios.c_ispeed 56",
            "const TIOCGWINSZ 0x40087468",
            "size nfds_t 4",
            "offset statvfs.f_bavail 24",
            "size statvfs.f_bavail 4",
        ] {
            assert!(v.iter().any(|l| l == want), "{want}");
        }
    }

    #[test]
    fn statvfs_reads_the_room() {
        let (free, frsize) = free_room(std::path::Path::new("/")).unwrap();
        assert!(frsize > 0 && frsize.is_power_of_two() && free % frsize == 0, "{free} {frsize}");
        assert!(free_room(std::path::Path::new("/no/such/dir/bko")).is_err());
        // A 0 fragment size: unread; a negative count cast: none free.
        assert!(room_of(0, 10).is_err());
        assert_eq!(room_of(512, (-3i64) as u64).unwrap(), (0, 512));
        assert_eq!(room_of(512, 10).unwrap(), (5120, 512));
        assert_eq!(room_of(1 << 20, i64::MAX as u64).unwrap(), (u64::MAX, 1 << 20));
    }

    #[test]
    fn fields_cover_every_control_char() {
        let b = TermiosBuf::new(0);
        assert_eq!(b.fields().iter().filter(|(n, _)| n.starts_with("c_cc[")).count(), NCCS);
    }
}
