# bko-rescue: the terminal layer and its widgets

Status: approved 2026-11-19, with every recommendation (D1-D13); D14 (dry run) added at the user's request 2026-11-24.  RT1 and RT2 built 2026-11-24 (see "What RT1 and RT2 found"), RT4 and RT5 the same day ahead of RT3, with a provisional table (see "What RT4 and RT5 found"), RT6 and RT7 after them (see "What RT6 and RT7 found"), RT8 after those (see "What RT8 found"), RT3 the same day on every console of the seven images, its findings folded into the table (see "What RT3 found"); RT11 on 2026-11-25 (see "What RT11 found"); RT12's first part (Disks, Passphrases, Resume, Review) the same day (see "What RT12 part 1 found"), its second part (Restore, Done, Failure) too (see "What RT12 part 2 found"); the layout from `bko-holt stick --copy` 2026-11-26 (see "What stick --copy changed"); RT9's code 2026-12-08 (see "What RT9 built": bko-rescue an optional tool in every image build, the rescue-bin set, the round's commit check; no rescue-bin filled and no image round yet); required on every image from 2026-12-14 (the user: "Ship bko-rescue from now on"; see "Required on every image"), still a tool, not the console until RT13; RT13 built 2026-12-19 on the branch `bko-rescue` (see "What RT13 built": the launchers, the test hooks, fonts, the dry run's GRUB entry; no image built with it yet); RT14 built 2026-12-19 on the same branch (see "What RT14 built": HoltTest1 `HT_VARIANT=rescue`; Linux plain and full screen PASS; after the review FreeBSD, OpenBSD, NetBSD and DragonFly plain and full screen PASS 2026-12-20 with this branch's bko-rescue and bko-holt put on the image, and again from the committed harness after the second review (`rt16a`, 7f8f0462); illumos (omnios60) plain and full screen PASS the same day, the same way; Haiku (haiku6) built, plain and full screen stopped at Make filesystems (bko-holt's load needs a restart there that neither it nor bko-rescue made); fixed 2026-12-20, plain and full screen PASS (`rt17f`, its logs since deleted; again after the review of 602cbef6, `rt18a`, and of e83e39e6, `rt19a`; with the boot told by its identity, not the clock, `rt20a`, and after that change's review, `rt21a`) (see "Haiku: the restart after partitioning" and "Haiku: the boot's identity"): bko-holt stops after partition on Haiku (exit 6), bko-rescue shows Restart to go on, and Go on resumes after the restart; the disk holding the backup is refused there too).  The `plymouth` branch's PL7 (2026-12-20; docs/design/plymouth.md) added to the Linux launcher the failed-units line in the first notes and on the status screen and the doubled 32x16 font with its step-down rule (see "What RT13 built").  HoltTest2's `GUEST+rescue` cells, and ImgTest2 asking a PASS of them for an image's bko-rescue, 2026-12-23 (see "The +rescue cells").  RT10's own spec (D12), `holt-json.md`, approved 2026-11-24 with every recommendation (J1-J21); D14's first lock amended by J6.

An implementation plan for the stick's terminal UI that `ui.md` describes and
the user decided on 2026-11-19: one Whiptail-style 80x24 program,
`bko-rescue`, on all seven rescue platforms, in Rust, with our own small
terminal layer and widgets, no crates and no C by default.  It covers the
crate, the terminal layer, the screen buffer, the widgets, plain mode, the
console spike, building and shipping, and the tests.  The restore screens on
top are later steps, scoped here but not designed in detail: they wait on
bko-holt's `--json` protocol, which isn't built.

**Conventions.** est. marks an estimate.  *Check* marks a fact the repo
doesn't settle, to be settled at the step named (most at RT1's header test or
RT3's spike).  RT1-RT14 are the steps, D1-D13 the decisions left to the user.
Code references are to main at b9cacea plus the uncommitted tree, read
2026-11-19.  Nothing was built or run for this plan.

## Summary

- **One crate, `rescue/`,** beside `holt/`, building one file, `bko-rescue`.
  No dependencies: no crates.io, no C.  It builds offline with
  cargo alone (Rust 1.95 is the floor, 1.85 until 2026-12-28) and the way `build-holt.sh` builds bko-holt.
  It shares one file of holt's source, the JSON reader (`holt/src/json.rs`),
  and links nothing of bko-holt (D2).
- **Four layers:** the terminal (raw mode, size, keys, output profiles), a
  screen buffer with diffed redraw, Whiptail's widgets, and plain mode.  The
  app talks to one dialog API, a `Ui` trait, with three implementations:
  full screen, plain, and scripted (for tests).
- **FFI** is hand-written `extern "C"` in four `cfg` families (Linux, the
  four BSDs, illumos, Haiku).  A header test in each build guest compares our
  sizes, offsets, constants and symbol names with a small C program built
  there.  A C shim of about 50 lines comes in only on the triggers below.
- **Console profiles** pick UTF-8, DEC or ASCII line drawing, and colour or
  none, from the OS, the tty's name, TERM and the locale.  The launcher and
  two keys on the first screen can force either.
- **The spike comes first** (RT2, RT3): a box, a list, a gauge and a password
  field on every platform's screen console and serial console, OpenBSD and
  DragonFly first.  What it finds goes into the profile table before the
  layer is finished.
- **Shipping:** built in the same guests as bko-holt, pinned in its own set,
  on the images first as a tool whose self-checks run in every boot-test, and
  only later as the console.
- **Tests:** golden screens at 80x24, byte-level checks of what each profile
  sends, fuzz-style tests of the key decoder and every parser (all inside
  `cargo test`), a pty harness against a fake bko-holt, boot-test checks, and
  at the end a HoltTest1 variant that drives bko-rescue over the serial
  console.
- **Size:** about 1,750-2,400 lines for the layer, sanitiser, screen buffer
  and widgets.  ui.md's 1,400-1,900 counted the layer (400-600) and the
  widgets (1,000-1,300); the sanitiser and screen buffer add 300-450, and
  the layer comes out a little bigger (440-670).  Plain mode is 250-350
  more.  Tests not counted.
- **Time:** RT1-RT9, the TUI, ~8.5 d est.  RT10, the protocol in holt/,
  3-4 d est. here; its own spec (D12, `holt-json.md`) counts ~8 d for the
  core RT12 needs and ~16 d for all of it.  RT11-RT14, the screens, the
  launchers and whole-machine runs, ~9.5 d est.  About 26-34 d in all.

## Why this order

- **The consoles are the unknown, not the widgets.**  ui.md's research found
  the colour-code and line-drawing traps from source code.  Only a real
  console shows what else is there (cursor hiding, combined SGR parameters,
  key sequences, timing at 9600 baud).  So a spike on real consoles comes
  before the layer is finished, and its findings are table entries, not
  rewrites.
- **The protocol doesn't exist yet.**  The layer, the widgets, plain mode and
  their tests need none of it.  The screens that do (Disks, Review, Restore)
  come after RT10.
- **On the images early.**  Once bko-rescue is on every image as a tool,
  every image round's boot-test runs its terminal self-checks on the real
  image, long before it becomes the console.

## What's settled already

From ui.md ("The stick's restore program", "Toolkit") and the user,
2026-11-19.  Not repeated in detail here:

- 80x24, centred on a bigger terminal; VT100 and 8 colours; no terminfo, no
  mouse, no 256 colours.  Colour never carries meaning alone.
- Only SGR 0, 1 (bold), 7 (reverse), 30-37 and 40-47.  Never `38;5` or
  `48;5`: OpenBSD's wscons and DragonFly's syscons read them as blink,
  underline and reverse; NetBSD's wscons drops them on VGA text.
- Line drawing: UTF-8 on the Linux VT, FreeBSD vt(4), Haiku's Terminal and
  illumos's framebuffer tem; DEC special graphics on NetBSD and OpenBSD
  wscons; ASCII on DragonFly syscons, illumos VGA text and serial consoles.
  Over ssh the locale decides.  A setting forces any of the three.
- Haiku's `struct termios` comes from beta6's `termios.h` (the libc crate's
  is older), and is changed only by read-modify-write.  `nfds_t` is
  `unsigned long` on Linux, illumos and Haiku, `unsigned int` on the BSDs.
  No `cfmakeraw` (illumos lacks it): flags are cleared by hand everywhere.
- Serial consoles report a 0x0 window: the launcher sets 80x24 with `stty`.
  illumos's tem prints escapes it doesn't know, so each console gets only
  what it takes.  The terminal is restored on panic and exit.  Resizes are
  noticed by `poll` timing out, not by a signal handler.  (ui.md's "What it
  looks like" still says "SIGWINCH"; its "Toolkit" section is the decision.)
- Keys: arrows, Tab, Enter, Esc (with a timeout), Space, Backspace and
  letters.
- Security: control characters and escape sequences stripped from every
  string shown; hard limits in every parser; passwords wiped after use,
  never in argv, only in a 0600 file in RAM.

## What the repo has

### In holt/, for reuse

| What | Reusable? | Why |
|---|---|---|
| `src/json.rs` (696 lines with tests) | Yes, as source | Uses only `std`; its tests use only `super::*`.  `parse` has a depth limit (256) but no size limit, so callers cap input first. |
| `src/sys.rs`'s FFI | The pattern only | Two declarations: `geteuid`, and `statvfs` with a `#[repr(C)]` struct for 64-bit Linux and a stub elsewhere, with SAFETY comments.  No termios, ioctl or poll anywhere in holt. |
| `sys::RealRunner` | No | It drops stderr (rustic-bko's errors are text there) and runs only tools in `SYSTEM_PATH`.  `FakeRunner`'s idea, a table of answers, is reused in the fake bko-holt. |
| `src/load/exec.rs` | No | Tied to `Cmd` and `Layout`, and it collects output in `String`s: the very thing ui.md wants changed. |
| `bytes::sha256_hex`, `probe/fat.rs` | Not as source | The config reader needs both (system.json's checksum; illumos's boot disk is found by its FAT boot sector).  `bytes.rs`'s tests need `crate::testutil`, so it can't be included alone.  See D11. |

A path dependency on the `bko_holt` crate works offline, but it isn't
clean.  It compiles all 57,000 lines of holt in every build guest for the
700 used.  It makes every holt commit (several sessions edit holt every day)
a reason to rebuild bko-rescue.  And it blurs ui.md's rule that the UI
"never links bko-holt's code".  So D2 recommends sharing `json.rs` as
source, and putting anything bigger in bko-holt itself (D11).

### The consoles, as the images start them today

| Platform | Screen | Serial | Started by |
|---|---|---|---|
| linux | `tty1`, `TERM` from agetty's `${TERM}` (*Check*: `linux`) | `ttyS0` (`ttyAMA0` on arm64 *Check*), 115200, `TERM` *Check* (`vt220`) | `getty@tty1` and `serial-getty@` drop-ins: `agetty --autologin root --login-program /usr/lib/backotter/console` |
| freebsd | `ttyv0`, TERM from `/etc/ttys`'s own field (*Check*: `xterm`) | `ttyu0`, `3wire.115200`, *Check* (`vt100`) | gettytab `backotter`, `backotter.serial`: `al=root:lo=/usr/local/lib/backotter/console` |
| netbsd | `ttyE0`, `wsvt25` (`wsconscfg -e vt100 0`) | `tty00`, `std.115200`, `vt100` | gettytab `bko.Pc`, `bko.serial` |
| openbsd | `ttyC0`, `vt220` | `tty00`, 115200, `vt220` | `autologin.c` (built in the image's build VM), which sets `TERM=vt220` on both |
| dragonfly | `ttyv0`, `cons25` | `ttyd0`, 115200 (**9600** on images before open question 2), `dialup` | gettytab `bko.Pc`, `bko.115200` (`bko.9600` before) |
| illumos | `/dev/console` (and `/dev/vt/N`), `sun-color` | `/dev/term/a`, or `/dev/console` when the kernel's console is `ttya`; 115200, `vt100` | SMF: `console-login` and `backotter/console:serial` run `on-tty` |
| haiku | a Terminal window (a pty), `TERM` *Check* (`xterm-256color`) | `on-serial.py`'s pty bridged to `/dev/ports/pc_serial0`, 115200, `vt100` | UserBootscript; launch_daemon runs `haiku/boot` |

All three launchers (`stick/layer/usr/lib/backotter/console`,
`stick/bsd/console`, `stick/haiku/console`) are today's placeholder: a status
screen and a menu ending `Choose [1-4]: `; Linux's ends `Choose [1-5]: `
since 2026-12-06 (item 5, the stick backup).  There, on `bko.stick-backup`,
the console starts `bko-stick-backup` on the primary console once per boot
before anything else (stick-backup-boot.md): when the TUI becomes the
console, that start stays first, before the TUI.  Item 6 and `bko.stick-restore` start
`bko-stick-restore` the same way (stick-restore-boot.md); item 6 shows only
when the stick holds a finished backup, and the TUI's own restore screen,
when it has one, follows the same rule: no restore is offered from a stick
that holds no backup.

Since RT13 (see "What RT13 built") each of the three runs bko-rescue
first and keeps that menu behind it.

Three findings that shape the plan:

- **TERM can't tell OpenBSD's screen from its serial port** (`autologin.c`
  sets `vt220` on both), and **only TERM tells Haiku's two consoles apart**
  (both are ptys).  So detection goes by tty name first, TERM second.
- **DragonFly's serial console ran at 9600 baud** (960 bytes a second;
  boot-test.py's `TYPING_RATE` for it, kept for QEMU's unpaced UART).  A
  full 80x24 colour frame is about 3 KB, about 3 s there.  Diffed redraw
  isn't an optimisation on such a line; it's what makes it usable.  Images
  since open question 2 run it at 115200 (built 2026-12-09, at the next
  image round); a stick built before still runs 9600.
- **boot-test.py, img-boot.py and test_holt_img.py wait for
  `Choose [1-4]: ` and type `1` for the shell.**  ImgTest2's `+img` cells and
  every boot-test depend on it.  Making bko-rescue the console would break
  them unless they learn its first screen (D7, RT13).

### Test tools to build on

- `stick/boot-test.py`: boots an image in QEMU, drives the serial console
  (its `Console` class: `expect`, `send`, per-platform typing rates), runs
  `stick/PLATFORM/checks.sh` line by line.
- `testvm/holttest1d/img-boot.py`: HoltTest's `+img` variant, the image as
  the rescuer, sshd brought up from the serial shell with a per-run key.
- `testvm/console-boot.py`: types passphrases at boot prompts over serial.
- `testvm/qubes/qubes-drive.py` (`shot MONITOR PNG`: a screendump) and
  `testvm/guix/console-type.py` (typing on a virtual terminal with the
  monitor's `sendkey`): the screen console can be driven and photographed.
  `vm-run` passes QEMU options after `--`, so a monitor socket is one
  option.
- `testvm/holttest1d/build-holt.sh`: builds in each platform's build guest
  (`freebsd14`, `netbsd11`, `openbsd8`, `dragonfly6`, `omnios58`, `haiku6`),
  on a farm host for Linux, on Bigfoot for linux-arm64.  It checks
  `command -v cargo && command -v cc` in the guest and installs Rust (and
  gcc on illumos and Haiku) when missing, so every build guest has a C
  compiler by the time it builds.
- GateTest2's `gate:holt` (holt's `cargo test` in RAM) and `gate:bin`
  (`bincheck.sh`: static, ABI and version checks of shipped binaries).
- `testvm/pick-host` and `cmp-run.sh --reserve` for where jobs run.

## The crate

### Where it lives and how it builds

`rescue/` at the top of the repo, beside `holt/` (D1):

```toml
[package]
name = "bko-rescue"
version = "0.1.0"
edition = "2021"
rust-version = "1.95"
license = "GPL-3.0-or-later"      # it includes holt's json.rs
publish = false

# No dependencies, as holt/'s: offline, with cargo alone.
[dependencies]

[lib]
name = "bko_rescue"
path = "src/lib.rs"

[[bin]]
name = "bko-rescue"
path = "src/main.rs"

[profile.release]
lto = true
strip = true
```

- `Cargo.lock` is committed; builds and tests run `--locked --offline`.
- No cargo workspace: holt/ stays a crate on its own, as its build scripts
  and `gate:holt` expect.
- `src/json.rs` is `#[path = "../../holt/src/json.rs"] mod json;`.  The
  build scripts ship the tree from the repo root, `rescue/` plus
  `holt/src/json.rs`, so the relative path holds in a guest.
- An unsupported `target_os` is a `compile_error!`, not a silent stub.
  macOS builds too, for development only ("Testing", 2026-12-09): never a
  family of the images.
- Rust features used are all old: `offset_of!` (1.77, for the
  header test), `IsTerminal` (1.70), `OnceLock` (1.70).

### Modules

```
rescue/
  Cargo.toml  Cargo.lock  README.md
  abi/abi.c                 the header test's C side (RT1)
  src/main.rs               options: --plain --lines --colour --holt --rustic --dry-run,
                            and the hidden --abi --check-tty --profile --spike --demo
  src/lib.rs
  src/json.rs               holt's, by #[path]
  src/term/ffi.rs           extern "C" and the four families' constants      120-180
  src/term/tty.rs           raw mode guard, size, read with timeout, restore  80-120
  src/term/keys.rs          bytes to keys: a pure state machine               100-150
  src/term/event.rs         the poll loop: keys, Esc timeout, resize, signals (RT4)
  src/term/profile.rs       which console this is: lines, colour, caps        80-120
  src/term/out.rs           the escape sequences each profile may send        60-100
  src/text.rs               sanitise, width, wrap, truncate; the Clean type   100-150
  src/testkit.rs            for the tests: generator, goldens, byte checker (RT5)
  src/screen.rs             cells, the 80x24 canvas, diffed redraw            200-300
  src/widgets/              dialog frame, buttons, menu, radio list, input,
                            password, yes/no and message, gauge, text view;
                            focus and the full-screen runner                1,000-1,300
  src/ui.rs                 the Ui trait and the scripted implementation  (in the widgets'
  src/secret.rs             the password buffer and key files              count above)
  src/plain.rs              plain mode                                        250-350
  src/app/                  later (RT11, RT12): the screens, strings.rs, the
                            protocol client, following load
  tests/screens/            golden screens
  tests/bytes/              golden byte streams per profile
```

The terminal layer (`term/`) comes to 440-670 lines, against ui.md's
400-600: the profile table and the sequence rules are a little bigger than
counted then.  ui.md didn't count the screen buffer and the sanitiser.

The dialog API (RT6):

```rust
pub enum Answer<T> { Ok(T), Back, Shell, Quit }
pub trait Ui {
    fn menu(&mut self, d: &Menu) -> Answer<usize>;
    fn radio(&mut self, d: &Radio) -> Answer<usize>;
    fn input(&mut self, d: &Input) -> Answer<String>;
    fn password(&mut self, d: &Password) -> Answer<Secret>;
    fn yes_no(&mut self, d: &Question) -> Answer<bool>;
    fn message(&mut self, d: &Message) -> Answer<()>;
    fn view(&mut self, d: &TextView) -> Answer<()>;
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()>;
}
```

`FullScreen` and `Plain` implement it for people, `Scripted` (a queue of
answers, a record of what was asked) for the app's tests.  The app never
touches the terminal.

## The terminal layer

### Raw mode

- Read the terminal's settings with `tcgetattr` into a buffer of our struct
  followed by 128 spare bytes, so that a real struct bigger than ours can't
  overrun it.  Keep that whole buffer as the original.
- Change only what raw mode needs, in place (read-modify-write, on every
  platform, not only Haiku): clear `ICANON ECHO ECHONL ISIG IEXTEN` in
  `c_lflag` and `BRKINT ICRNL INLCR IGNCR ISTRIP INPCK IXON` in `c_iflag`;
  set `VMIN` 1 and `VTIME` 0.  Leave `c_cflag` alone: the line's speed and
  framing are the launcher's.  Leave `OPOST` alone: every output is
  positioned explicitly, so it doesn't matter, and plain mode wants it.
- With `ISIG` off, Ctrl-C and Ctrl-Z arrive as bytes and are ignored.  No
  signal comes from the keyboard.
- Write the settings back with `tcsetattr(TCSADRAIN)`, then read them again
  and check the cleared bits read back cleared.  `--check-tty` does exactly
  this round trip and restores the original, for checks.sh.

### Size and resize

- `ioctl(TIOCGWINSZ)` at start and at every `poll` timeout (250 ms, est.).
  A changed size means a full redraw.
- 0x0 (a serial line, or Haiku's serial pty) is taken as 80x24, though the
  launcher sets it with `stty` too (RT13).  `--profile` says which it was.
- Bigger than 80x24: the 80x24 canvas is centred and the background fills
  the rest.  Smaller: see D10.

### Input and keys

- Read fd 0 directly (a `File` from the raw fd, never dropped), not
  `std::io::stdin()`, whose buffer would hide bytes from `poll`.  `poll` on
  fd 0 with the tick's timeout, or the Esc timeout when an ESC is pending.
- `keys.rs` is a pure state machine: bytes in, keys out, with no I/O, so it
  can be tested and fuzzed alone.
  - Arrows: `ESC [ A-D` and `ESC O A-D`; a modifier form (`ESC [ 1 ; 5 A`)
    is the plain arrow.
  - Enter is CR or LF; CR followed by LF is one Enter.  Backspace is 0x7F or
    0x08.  Tab 0x09, Space 0x20.
  - Esc: an ESC with nothing after it within the timeout (100 ms est.; RT3
    measures serial and IPMI-style lines, and serial may need longer).
  - Any other CSI or SS3 sequence is read to its final byte and dropped, at
    most 32 bytes; anything longer is dropped and the decoder resets.  The
    Linux console's F1 to F5 (`ESC [ [ A-E`) are dropped whole; an `ESC [ [`
    with anything else after it (a key of its own on some consoles) is
    dropped alone.
  - Other control bytes are dropped.  Printable bytes, and whole UTF-8
    sequences, are characters.
- The small key set is for moving around: arrows, Tab, Enter, Esc, Space,
  Backspace and letters as commands.  Text and password boxes take every
  printable character, since a passphrase can hold anything and Review's
  confirmation is the end of a serial number, digits included.
- We never ask the terminal anything (no device attributes, no cursor
  report), so nothing ever arrives that isn't a key.

### Output and profiles

A profile is three things: the line style (UTF-8, DEC or ASCII), colour or
none, and the capabilities that console was seen to take (RT3).  `out.rs`
writes only:

| Sequence | Use | Sent |
|---|---|---|
| `ESC [ r ; c H` | move | always |
| `ESC [ 2 J` | clear | on a full redraw, where RT3 finds it works (*Check* syscons, tem); else spaces |
| `ESC [ … m` with 0, 1, 7, 30-37, 40-47 | attributes | always, joined with `;` where RT3 finds that works (*Check* syscons, tem); else one parameter each |
| `ESC [ ? 25 l` / `h` | hide and show the cursor | where RT3 finds it works; elsewhere the cursor is parked at the focused field |
| `ESC ( 0` / `ESC ( B` | DEC line drawing on and off | DEC profile only, around runs of line glyphs |

Nothing else: no `ESC [ K` (erasing with a background colour differs by
console), no scrolling regions, no `ESC 7`/`ESC 8`, no alternate screen, no
bright colours (90-97), no titles, no queries.  The last cell of the last
row is never written, so no console scrolls.

Line glyphs are stored in the buffer as glyphs and turned into bytes per
profile:

| Glyph | UTF-8 | DEC | ASCII |
|---|---|---|---|
| horizontal, vertical | U+2500, U+2502 | `q`, `x` | `-`, `\|` |
| corners | U+250C U+2510 U+2514 U+2518 | `l k m j` | `+` |
| tees | U+251C U+2524 U+252C U+2534 | `t u w v` | `+` |

The gauge's bar is reverse-video spaces in every profile, with the percentage
in figures beside it, so it needs no block glyphs and no colour.

Colours, where there are any: the background white on blue (37;44), the
dialog black on grey (30;47), its shadow black (40), focus reverse and bold.
In mono, focus is reverse and bold, and that's all.  The exact palette per
console is RT3's to confirm.

### Restoring the terminal

- A guard restores on every exit path: reset attributes, `ESC ( B` if DEC,
  show the cursor, clear, home, then the original termios (`TCSADRAIN`).
- A panic hook does the same before the message prints, so the message is
  readable.  The original is kept in a `OnceLock` the hook can reach.
- SIGTERM and SIGHUP get a handler that only sets an atomic flag; `poll`
  then returns `EINTR` (read through `std::io::Error::last_os_error`, so no
  errno FFI; *Check* on each family that `poll` isn't restarted) and the
  main loop restores and exits.  The only other handler is the demo's
  restore page's (RT8): while its child runs, SIGINT, and in plain mode
  SIGHUP and SIGTERM, set the same flag, so the child is stopped and the
  key file removed before the signal ends the program.
- Nothing can catch SIGKILL, so the launcher runs `stty sane` after
  bko-rescue exits for any reason, before starting it again (RT13).
- `read` returning 0 (the terminal hung up) ends the program cleanly.

### The FFI table

Declared in `term/ffi.rs`, one `cfg` block per family.  Expected values come
from the libc crate, Haiku's from beta6's `termios.h`.  **Every value in this
table is *Check* until RT1's header test passes in that family's guest.**

| Item | Linux (glibc; x86_64, aarch64) | FreeBSD, NetBSD, OpenBSD, DragonFly | illumos | Haiku |
|---|---|---|---|---|
| `tcgetattr`, `tcsetattr` | functions | functions | functions | functions |
| `struct termios`, expected size | 60 | 44 | 36 | 30 (beta6 header, RT1) |
| `TCSANOW`, `TCSADRAIN` | 0, 1 | 0, 1 | ioctl numbers (`TCSETS`, `TCSETSW`) | 1, 2 |
| flag bits, `VMIN`/`VTIME` indices | libc crate | libc crate, per OS (expected equal) | libc crate | beta6 header |
| `ioctl`'s request parameter | `unsigned long` | `unsigned long` | `int` | `unsigned long` *Check* |
| `TIOCGWINSZ` | 0x5413 | 0x40087468 | 0x5468 | 0x800c (`TCGETA + 12`) |
| `struct winsize` | four `unsigned short` | same | same | same |
| `poll`, `nfds_t` | `unsigned long` | `unsigned int` | `unsigned long` | `unsigned long` |
| `struct pollfd`, `POLLIN` | int, two shorts; 1 | same | same | same *Check* |
| `signal`, `SIGHUP`, `SIGINT`, `SIGQUIT`, `SIGTERM` | 1, 2, 3, 15 | 1, 2, 3, 15 | 1, 2, 3, 15 | 1, 2, 3, 15 *Check* |
| `raise`, `SIG_DFL` | function, 0 | function, 0 | function, 0 | function, 0 *Check* |
| `ttyname` | function | function | function | function |
| later (RT12): `setsid`, `kill` | functions | functions | functions | functions |
| `statvfs` (holt-json.md's open question 17): `f_frsize`, `f_bavail` offsets, 8 bytes each | 8, 32 | FreeBSD 64, 0; NetBSD 16, 48 (`__statvfs90`); OpenBSD, DragonFly 8, 32 | 8, 32 | 8, 32 |

`ioctl` is declared variadic (`fn ioctl(fd: c_int, req: Req, ...) -> c_int`).
`isatty` comes from `std::io::IsTerminal`, errno from `std`.  Nothing else.

### The header test

- `bko-rescue --abi` prints our view, one fact a line:
  `size termios 60`, `offset termios.c_lflag 12`, `const TIOCGWINSZ
  0x5413`, `size nfds_t 8`, and so on, every item of the table, with
  `offset_of!` for the offsets.
- `rescue/abi/abi.c` (~80 lines) prints the same lines from the system's
  headers with `sizeof`, `offsetof` and the macros.
- **Symbol names too.**  Sizes and offsets can all agree while a header
  renames a function (NetBSD's `__RENAME`, for one).  The test lists the
  undefined symbols of the C program (`nm -u`) and of bko-rescue (its
  dynamic imports) for each function in the table, and compares them.  A
  rename is then one `#[link_name]`.
- **Where it runs:** in each build guest, in the same boot as the build,
  just after it: `cc -o abi abi.c && ./abi >c.txt && ./bko-rescue --abi
  >rs.txt && diff c.txt rs.txt`.  A difference fails the build.  Every build
  guest has `cc` (see "Test tools").  Linux runs it on the build host
  (Debian 13's glibc headers, *Check* `libc6-dev` on the hosts) and on
  Bigfoot for arm64.
- **Where the image differs from its build guest:** only FreeBSD, built on
  `freebsd14` for a 15.1 image.  The test runs once more in the `freebsd15`
  guest, whose base system has `cc`.  The other images' releases match their
  build guests (NetBSD 11.1, OpenBSD 8.0, DragonFly 6.4.2, OmniOS r151058,
  Haiku r1beta6).
- **On the images, without a compiler:** `bko-rescue --check-tty` (the raw
  mode round trip above, plus a check that every byte it didn't mean to
  change came back unchanged) runs in each image's checks.sh on the serial
  console.  It can't see a wrong offset that happens to round-trip, which is
  why the header test exists; it does catch a platform that ignores a
  setting.

### The C shim, and what triggers it

Not built unless one of these happens:

- the header test shows a layout or constant that depends on feature macros
  (`_POSIX_C_SOURCE`, `_XOPEN_SOURCE`, `__EXTENSIONS__`, `_BSD_SOURCE`) in a
  way one Rust declaration can't match for the library actually linked;
- a function in the table is a macro or inline in the header, so the C
  program calls something Rust can't name with `#[link_name]`;
- `--check-tty` or the spike shows a call misbehaving (a setting not taking,
  bytes changed) though the header test passes.

Then, on that platform only: `rescue/shim/tty.c`, about 50 lines, no strings
and no parsing: `bko_tty_raw(fd, save, len)`, `bko_tty_restore(fd, save,
len)`, `bko_tty_size(fd, &rows, &cols)`.  A `build.rs` compiles it with the
guest's `cc` through `std::process::Command` (no `cc` crate) when
`target_os` is that platform.  +0.5 d est.

## Console profiles

Decided in this order, first match wins:

1. **Plain mode:** `--plain`, or stdin or stdout not a terminal, or `TERM`
   unset or `dumb`.
2. **Overrides:** `--lines utf8|dec|ascii` and `--colour on|off`, or the same
   from `BKO_RESCUE_LINES` and `BKO_RESCUE_COLOUR`, which a launcher sets
   (D4).
3. **A pseudo-terminal on any platform but Haiku** is ssh (the images start
   no other).  The locale decides the lines: the first of `LC_ALL`,
   `LC_CTYPE`, `LANG` that is set, UTF-8 if it says `UTF-8` or `utf8`, else
   ASCII.  Colour unless `TERM` is `vt100`, `vt102` or `vt220`.  The tty's
   name decides, not `SSH_TTY`, which `sudo` drops (*Check*).
4. **By platform and tty name:**

| Platform | tty | Lines | Colour |
|---|---|---|---|
| linux | `tty1`-`tty63` | UTF-8 | yes |
| linux | `ttyS*`, `ttyAMA*`, `ttyUSB*`, `hvc*` | ASCII | D3 |
| freebsd | `ttyv*` | UTF-8 | yes |
| freebsd | `ttyu*` | ASCII | D3 |
| netbsd | `ttyE*` | DEC | yes |
| netbsd | `tty0*` | ASCII | D3 |
| openbsd | `ttyC*` | DEC | yes |
| openbsd | `tty0*` | ASCII | D3 |
| dragonfly | `ttyv*` | ASCII | yes |
| dragonfly | `ttyd*` | ASCII | D3 |
| illumos | `console` or `vt/N`, the kernel's console on the screen, framebuffer | UTF-8 | yes |
| illumos | the same, VGA text | ASCII | yes |
| illumos | `term/*`, or `console` when the kernel's console is `ttya` | ASCII | D3 |
| haiku | `TERM` starting `xterm` (the Terminal) | UTF-8 | yes |
| haiku | any other `TERM` (`on-serial.py` sets `vt100`) | ASCII | D3 |

5. **Anything else:** ASCII, no colour.

RT3 changed this table (OpenBSD's screen split by its display type, DragonFly's
and illumos's rows, `L` skipping what a console can't draw, Haiku's Terminal
row by locale): "What RT3 found" and `profile.rs` have the rows as built.

- **illumos's two tem modes** need a sign the spike has to find (*Check*):
  a UEFI boot is always a framebuffer; on a BIOS boot, candidates are the
  window's pixel size from `TIOCGWINSZ`, a size other than 80x25, or the
  loader's `framebuffer` setting in `prtconf -v`.  If nothing is reliable,
  illumos's screen is ASCII, with `--lines utf8` to force.
- **Over ssh on the non-Linux images** the client's locale never arrives:
  `stick/bsd/sshd_config.backotter` has no `AcceptEnv`.  Ubuntu's stock
  `sshd_config` has `AcceptEnv LANG LC_*` (*Check* on the slim image).  D13.
- **The first screen** shows `L: line style  C: colour` on its keys line.
  That line is ASCII text in every profile, so it stays readable when the
  boxes don't.  `L` cycles UTF-8, DEC, ASCII, skipping the styles the
  console doesn't draw (RT3: each row's `draws`); `C` toggles colour (D4).
- `bko-rescue --profile` prints what it decided and why (OS, tty, TERM,
  locale, size), for checks.sh and for bug reports.

## Screen buffer and redraw

- A cell is a glyph (a character, or a line glyph) and an attribute byte
  (foreground, background, bold, reverse).  The canvas is 80x24; the
  terminal's own size only places it.
- Two buffers: what's on the terminal and what's wanted.  A frame compares
  them row by row and, for each run of changed cells, writes one move, the
  attribute changes and the glyphs, with charset switches only around line
  glyphs (DEC).  The whole frame is built in a `Vec<u8>` and written with
  one `write_all`.
- **Byte budget** (tested, RT5): a gauge step is under 40 bytes; moving the
  selection in a list is under 200; a full colour frame is under 4 KB (UTF-8
  box glyphs are 3 bytes each).  At 9600 baud (an older DragonFly stick's
  serial line) those are 40 ms, 0.2 s and up to 4 s.
- **A full redraw** at the start, after a resize, at each new dialog, and
  every 60 s while a dialog waits (every 5 min on a serial line at 19200
  baud or less, by the speed tcgetattr reads, not the tty's name: an older
  DragonFly stick's 9600-baud `ttyd0`; open question 2).  Kernel messages print on the console on every platform and
  garble the screen; the periodic redraw heals it (see Risks).
- `screen.rs` dumps a canvas as text for golden screens: 24 lines of
  glyphs (line glyphs as UTF-8), then 24 lines of attribute letters.

## Widgets

Whiptail's set, with cursive's Dialog, SelectView and EditView as the model
(ui.md):

| Widget | What it does | Lines, est. |
|---|---|---|
| Dialog frame | centred box, title in the top border, shadow in colour, a body area, the buttons row; the backtitle (`BackOtter rescue`) on row 1 and the keys line on row 24 | 150-200 |
| Buttons row | `<  OK  >  < Back >`, focus by reverse and bold | 60-80 |
| Menu | tag and description per item, scrolls with `^` and `v` markers, arrows move, a letter jumps to the next item starting with it | 150-200 |
| Radio list | the menu's list with `(*)` and `( )`; Space selects | 80-120 |
| Text box | one line, scrolls sideways when longer than the field, a length limit; typing and Backspace only (D9) | 100-150 |
| Password box | the text box over a `Secret`, showing `*` per character (D8) | 60-80 |
| Yes/no, message | wrapped text that scrolls where it doesn't fit, `<Yes> <No>` or `<OK>` | 80-100 |
| Gauge | the bar, the percentage in figures, a line of text, a timer | 60-80 |
| Text view | scrolling text (the command plan, the log's end, a dialog's own text that doesn't fit); arrows by line, Space by page, Backspace back a page | 120-160 |
| Focus and runner | Tab cycles body and buttons; Enter presses; Esc is Back; the poll loop with ticks and resizes | 100-150 |

All of them draw into a canvas and take keys; none does I/O.  Each widget
takes only `Clean` strings (below), so an unsanitised string can't reach the
screen: the type system says so.

## Plain mode

- The same `Ui` calls as numbered questions and answers, one line at a
  time, in cooked mode:

  ```
  BackOtter rescue (plain mode)
  Step 2 of 9: Machine
    1) lovelace   newest backup 2026-11-04, the stick's copy is 3 days old
    2) babbage    newest backup 2026-10-30
    b) back   s) shell
  Choose [1-2, b, s]:
  ```

- No escape sequences at all.  Passwords are read with `ECHO` off (the same
  read-modify-write), byte by byte into the `Secret`, never through a
  `String`.
- Progress is one line per stage, and a percentage line at most every 10%
  or 60 s: nothing rewrites a line with CR, so a screen reader and a serial
  log both read it.
- `ISIG` stays on, so Ctrl-C ends bko-rescue; the launcher starts it again,
  and a restore keeps going (load isn't its child, RT12).
- The same sanitiser applies: plain mode prints the same untrusted strings.

## Security

- **Every outside string is sanitised before it can be shown.**  That's
  everything from bko-holt, rustic-bko, the config partition and the disks
  (models, serials, labels, hostnames, paths, log lines, error text).
  `text::clean` makes a `Clean`, the only string type widgets accept:
  - C0 controls and DEL become `?`; a tab becomes a space; newlines survive
    only where a widget wraps text (the text view splits on them first).
  - C1 controls (U+0080-U+009F) become `?`: a terminal not in UTF-8 mode
    reads 0x9B as CSI.
  - In the UTF-8 profile, non-ASCII is kept only from a table of width-1
    letters (Latin-1, Latin Extended-A and -B, Greek, Cyrillic), minus
    combining marks.  Everything else becomes `?`: bidi controls, zero-width
    characters, wide characters, emoji, private use.  In DEC and ASCII,
    every non-ASCII character becomes `?`.  The profile substitutes at
    render, so switching profiles needs no re-cleaning.
  - Each field has a cap before wrapping: hostname 64, model 48, serial 48,
    a problem's text 2 KiB, a log line 512 (est.).
  - Our own strings (later `app/strings.rs`) are checked by a test to pass
    through `clean` unchanged.
- **Hard limits in parsing:**
  - JSON is read only after capping its source: a plan 8 MiB, status
    64 KiB, one event line 64 KiB, a snapshot list 16 MiB, a `system.json`
    32 MiB (holt's corpus's largest dump is 3.3 MB, `omnios58-mirror`).
    Since D11 bko-rescue reads no system.json: bko-holt does, up to its
    `SYSTEM_MAX` (64 MiB), and the backup tool writes none bigger
    (holt-json.md's open question 13).
    `json.rs` adds its depth limit of 256.
  - The key decoder: 32 bytes a sequence.  Plain mode: 4 KiB a line.  Text
    box: 256 characters.  Password: 1 KiB.
  - A stderr kept for a message: its last 64 KiB.
- **Passwords:**
  - `Secret` is a buffer of fixed capacity (1 KiB) allocated once and never
    grown, so no copy is left in freed memory.  It is zeroed with volatile
    writes and a compiler fence on drop, and has no `Debug` or `Display`.
  - The screen shows `*`; no cell holds the secret.  The spike shows only a
    count.
  - Written only as ui.md says: a 0700 directory in RAM, a 0600 file made
    with `O_EXCL`, no trailing newline, the path passed as `--key-file
    NAME=PATH` or `--password-file`.  Never in argv, never in the
    environment, never in a log.
  - The LUKS2 headers a dump kept are key material too: fetched into the
    session's `h/` (0700, each 0600) and wiped with the session or the
    snapshot ("What the LUKS headers' fetch changed").
  - Removed when the program that reads it exits.  Load outlives the UI, so
    a restarted bko-rescue removes key files only once load's process is
    gone, and the bko-rescue that started it, which may still have runs to
    start, not at its own start.  When it can't tell whether load runs, it
    keeps them and says so.
  - Wiped sooner, at the restore's `keys_done` (holt-json.md's open
    question 25; approved 2026-12-10 by the user, built 2026-12-10): every
    committing run hands bko-holt the session's `password`,
    `recovery-password`, `ssh-key`, `repo-url` (a REST address with its
    login, BB12) and every `kN` there as `--wipe-secret
    FILE` (`sys::secret_files`), and bko-holt's boot stage wipes them with
    its own keys right after its key steps, so they are gone before
    anything runs from the restored system whatever bko-rescue is doing
    then (the log view, Cancel?, or gone after Shell, Plain or Quit: review
    of 2026-12-10).  On reading `keys_done` bko-rescue wipes whatever of
    them is left (and a followed session's, once the bko-rescue that
    started it is gone and has started no other run since:
    `sys::wipe_secrets`) and forgets them; that look
    comes only when the progress screen ticks, so it is the second line,
    not the guarantee.  Try again and Install without an entry then pass none of
    them, nor `--repo` or `--snapshot`, and run only boot and close (and
    mount first, when status's Go on gives mount, boot, close: the tree
    unmounted after the failed boot stage, the copy complete; audit review
    P-1); a
    passphrase their new plan still asks for (`key_needed`, bko-holt's
    `keys.done` gone) is asked for again, only that one, typed once, and
    wiped again at that run's `keys_done`.  A Review fix after the wipe
    starts again from the password, and so does Disks from "the disks
    changed" (review of 2026-12-10).  `h/` (the LUKS2 headers) stays.
    The review's answers (approved 2026-12-10 by the user, all built):
    `--wipe-secret` is accepted; the repository password and the sftp key
    are wiped with the passphrases, and a restart through Review asks for
    them again; the refusal after a failed close and the fill/fill-lv
    resume guard stay; full isolation from a hostile restored system is
    out of scope (holt-json.md's open question 25, "What the review of the
    wipe kept").
  - The stick's config copy in RAM (`/run/backotter/config`, key-access's
    copy made at boot: holt-json.md's "The copy made at boot",
    rescue-ram.md R5) is wiped if nothing later reads it (approved
    2026-12-10 by the user).  Not built: nothing wipes it today, and it
    still has readers after a restore's wipe: `bko-holt stick`, which
    reads it when the stick isn't there (`config_from` `ram_copy`), and
    bko-rescue's reports waiting in RAM, which take the stick they go to
    from its `source.json` (pending.rs, report.rs).  It is wiped only
    once none of them will read it.
  - The RAM directory: `/run/bko-rescue` on Linux, `/var/run/bko-rescue` on
    the BSDs and illumos (OpenBSD's `/var` is an mfs, per its checks.sh;
    *Check* the others), and on Haiku ui.md's open question 4.
  - *Check* that no image writes core dumps and that none has swap.  If one
    does, `setrlimit(RLIMIT_CORE, 0)` joins the FFI table.

## The spike (RT2, RT3)

**What it is.**  `bko-rescue --spike` on RT2's first cut of the layer: real
raw mode and the real FFI, but output not yet diffed.  It draws four cards,
each in the profile the table above expects for that console and, by key, in
the other two line styles and in mono:

1. a dialog box with a title, a shadow and two buttons, one focused;
2. a list of five items in a box three high, one selected, with the scroll
   markers;
3. a gauge going from 0 to 100% over 10 s, updating twice a second, with the
   bytes each update took shown under it;
4. a password field (`*` per key, Backspace), then the count typed.

Under every card, the last 16 keys decoded, by name, and the size it sees.
`--spike panic` panics on purpose, to see the terminal come back.

**How it runs.**  On the current rescue images (one per platform) under
QEMU, with a monitor socket, from a new `testvm/rescue/spike.py`:

- the serial console: pick Shell at the placeholder menu, bring sshd up as
  img-boot.py does, copy the binary into `/tmp` (RAM), then run the spike on
  the serial line itself.  The bytes are logged and replayed through the
  pty harness's screen interpreter (RT8; for RT3 a first version of it).
- the screen console: `sendkey` picks Shell at the screen's own menu and
  types the command and the test keys; `screendump` saves a PNG of each
  card (qubes-drive.py's `shot`).  The PNGs are what is judged, by Claude or
  the user.
- BIOS and UEFI each, since they give different consoles (VGA text and a
  framebuffer).  OpenBSD's kernel console stays on the screen, or QEMU's VGA
  gets no wsdisplay (stick/openbsd/build.sh's note).
- ssh: from the host to the image's sshd, once with `LANG=C.UTF-8` and once
  with `LANG=C`, on Linux and one BSD.
- the header test in each build guest, in the same run.

**Order:** OpenBSD and DragonFly first (the consoles ui.md's research found
trouble on), then NetBSD, FreeBSD, illumos, Linux, Haiku.

**Pass criteria, every console:**

- box corners and lines continuous, in the expected style, nothing stray
  (no `(0` printed, no stray `[`);
- colour as intended: white on blue, black on grey, no blink, no underline;
  in mono, still readable;
- focus visible as reverse and bold, in colour and in mono;
- the list's selection moves with the arrows, and the markers show;
- the gauge fills, each update under 40 bytes;
- the password field shows one `*` per key, Backspace removes one, and the
  count is right;
- each of the arrows, Tab, Enter, Esc, Space, Backspace and a letter is
  decoded once and right; Esc alone is seen within the timeout;
- after quitting and after `--spike panic`, `stty -a` reads as before
  (scripted), echo works, and the cursor shows;
- the size: 80x24 on serial after `stty rows 24 columns 80`, and 80x24
  assumed from 0x0;
- `--check-tty` passes, and the header test passes in the build guest.

**And per platform:**

| Platform | Consoles | Expected | Also |
|---|---|---|---|
| openbsd | wscons on VGA text (BIOS) and on the framebuffer (UEFI); `tty00` | DEC, colour; serial ASCII | 30-37 and 40-47 show no blink, underline or stray reverse |
| dragonfly | syscons (BIOS; UEFI *Check*); `ttyd0` at 9600 (115200 since open question 2) | ASCII, colour; serial ASCII | a full frame's time at 9600 baud; typing at 960 bytes a second |
| netbsd | wscons on VGA text and genfb; `tty00` | DEC, colour | colour on VGA text |
| freebsd | vt(4) on VGA text and efifb; `ttyu0` | UTF-8, colour | box glyphs in VGA text mode |
| illumos | tem on VGA text and on the framebuffer; `ttya` | ASCII on text, UTF-8 on the framebuffer | no unknown escape printed; a sign telling the two modes apart |
| linux | VGA text (BIOS), fbcon (UEFI); `ttyS0`; ssh | UTF-8, colour; serial ASCII | ssh with both locales |
| haiku | the Terminal; the serial pty | UTF-8, colour; serial ASCII | a resize of the Terminal window redraws within 0.5 s; which arrow form the Terminal sends |

**What changes with the outcome.**  The findings go into this doc ("What
RT3 found") and into `profile.rs`'s table, before RT4:

- a console that misdraws its expected line style gets another default
  (say, OpenBSD's VGA text to ASCII): one table row;
- a sequence a console doesn't take (cursor hiding, joined SGR parameters,
  clear) is turned off for that console, with its fallback (park the cursor;
  one parameter each; clear with spaces);
- unreadable colours, or bold shown as blink, give that console a palette
  change or mono by default;
- the Esc timeout changes if keys split on serial or ssh;
- a header-test mismatch a declaration can fix is fixed in RT4; one of the
  shim's triggers adds the shim (+0.5 d) on that platform;
- no reliable sign for illumos's tem mode: ASCII there, UTF-8 by setting;
- full frames at 9600 baud too slow to use: plain mode by default on
  DragonFly's serial line, or a faster line (open question 2: the faster
  line, 115200, built 2026-12-09);
- a console that does better than planned (DragonFly's syscons showing CP437
  box glyphs, say) is noted, but changes nothing without the user (open
  question 1).

## Building and shipping

### Builds (RT3 for the spike, RT9 for good)

- `build-holt.sh` learns `HOLT_CRATE=rescue` (D5).  The source is a
  repo-shaped tree: `rescue/` and `holt/src/json.rs`, tarred from the root
  with those two paths.  The binary is `bko-rescue`, and the header test
  runs after the build in the same guest boot.  `--keep` lets one guest build
  both crates, as it already does for repeated builds.  Since 2026-12-22 each
  build also writes `bko-rescue.code`, the digest of the sources that it
  built (since 2026-12-24), and `bko-rescue.built`: the commit, read from `rescue/COMMIT`
  (which `git archive` fills in; `unknown` from a checkout), the binary's
  SHA-256, and what bko-rescue's own tests said.  A Linux build runs those
  tests (`cargo test`, about two minutes) when the tree also has what they
  read, `holt/src/bip39-english.txt` and `testvm/rescue`; the guests' builds
  say `none`.  Exit 3 when they fail.
- **Linux amd64:** on a farm host, rustup's 1.95.0 (`HOLT_RUST_TOOLCHAIN`),
  `+crt-static`, as bko-holt.  That is the floor too since 2026-12-28 (it was
  Debian 13's 1.85), so no build with another cargo is needed to hold it.
- **linux-arm64:** natively on Bigfoot, as `build-holt.sh linux-arm64`
  builds bko-holt (docs/design/arm64.md, A2).
- **FreeBSD, NetBSD, OpenBSD, DragonFly, illumos, Haiku:** in `freebsd14`,
  `netbsd11`, `openbsd8`, `dragonfly6`, `omnios58`, `haiku6`, with their
  packaged Rust.  Each has `cc` for the header test.
- Jobs go through `pick-host` and `cmp-run.sh --reserve`, in RAM, as
  bko-holt's builds do.

### The set and the images

- Binaries go to a pinned set of their own,
  `~/backotter-work/rescue-bin/PLATFORM/bko-rescue` with `COMMIT` and
  `SHA256SUMS`, written only by a refresh script, as `img-refresh-holt.sh`
  writes holt-bin (D5).
- Images carry it as a tool from RT9: optional at first (a missing binary
  was a warning, as `RUSTIC_REQUIRED` works for rustic-bko), required on
  every image since 2026-12-14, ahead of RT13 (the user: "Ship bko-rescue
  from now on"; see "Required on every image").  Its checks run in every
  boot-test (D6).
- Each image round builds rescue-bin and holt-bin from the same commit, or
  rescue-bin from a later one (holt-json.md's open question 32, approved
  2026-12-07).  The check is per platform: for each platform the image
  carries, the round reads `holt-bin/PLATFORM/COMMIT` and
  `rescue-bin/PLATFORM/COMMIT`, and refuses unless holt-bin's is
  rescue-bin's or an ancestor of it (`git merge-base --is-ancestor HOLT
  RESCUE` in the repository), and has each of `img_round.py`'s
  `RESCUE_HOLT_FLOORS` that rescue-bin's has (the bko-holt commits of
  the flags and api features bko-rescue passes or asks for:
  holt-json.md's open question 50).  A platform with bko-holt and no
  bko-rescue refuses, as any missing binary does (since 2026-12-14; it
  passed with a warning before), and so does one with bko-rescue and no
  bko-holt.  This round-time check is how open question 32's "its checks
  say so" is read: the boot test can't see bko-rescue's commit.
  bko-rescue's knowledge
  of the `bko-unchecked` tag isn't in the marker; the marker's
  `holt_features` lists bko-holt's `layouts_since`, and this check makes
  that name true of the image's bko-rescue too.  Built 2026-12-08 (RT9):
  `stick/img_round.py`'s `rescue_check`, over the platforms the round
  builds, from the reference host's facts.

### Files that change

RT9, the binary on the images:

| File | Change |
|---|---|
| `testvm/holttest1d/build-holt.sh` | `HOLT_CRATE=rescue`, the header test (begun in RT3) |
| new: `stick/img-refresh-rescue.sh` (or `img-refresh-holt.sh` taught both) | the rescue-bin set |
| `stick/make-img-bsd.sh` | `BKO_RESCUE_BIN`, copied into `in/` |
| `stick/build-backotter-layer.sh` | `/usr/local/bin/bko-rescue` from `BKO_RESCUE_BIN/linux/` (or `linux-arm64/`), with the same ELF-machine check |
| `stick/{freebsd,netbsd,openbsd,dragonfly}/build.sh` | install to `/usr/local/bin`; NetBSD's and OpenBSD's `in/` file lists; DragonFly's `ours_kb` |
| `stick/illumos/build.sh` | `usr/local/bin` (the keep list's `/usr/local/*` already covers it) |
| `stick/haiku/build.sh` | `system/non-packaged/bin`; `ours_kb` |
| `stick/img-one.sh` | `bins()` hashes it; `bko-rescue.commit` beside `bko-holt.commit` |
| `stick/*/checks.sh` (seven) | `bko-rescue --version`, `--check-tty`, `--profile` expecting serial and ASCII |
| `stick/*/manifest.sh` | `mf bin:bko-rescue` |
| `testvm/test2/gate/bincheck.sh` | bko-rescue in the static, ABI and version checks; GateTest2's bin layers pass it (2026-12-09, below) |
| `testvm/promote-bins.sh`, `stick/img-xcopy.sh` | rescue-bin promoted and fanned out as holt-bin is (2026-12-09, below) |

### What RT9 built

Code only, 2026-12-08; no bko-rescue built, no rescue-bin filled, no
image built.  Left: the eight builds (`build-holt.sh` with
`HOLT_CRATE=rescue`, through `pick-host` and `--reserved`; linux-arm64 on
Bigfoot), one `img-refresh-rescue.sh` per host, and one image round's
boot tests on every image (BIOS and UEFI).

- `stick/img-refresh-rescue.sh COMMIT [PLATFORM...]` copies the builds
  (`RESCUE_BUILD`, default `/bkoscratch/rescue-build/bin`, build-holt.sh's
  output) to `RESCUE_BIN` (default `~/backotter-work/rescue-bin`), each
  checked by its header test's `bko-rescue.abi.txt`, with `COMMIT` and
  `SHA256SUMS` written as `img-refresh-holt.sh` writes holt-bin's.
  `RESCUE_BIN` naming another directory is a staging set: no image lock
  is taken for it.  Eight platforms, linux-arm64 included.  Since 2026-12-22
  it refuses a build whose `bko-rescue.built` is missing or names another
  commit or binary, and any refresh at a commit where no Linux build
  (`linux` or `linux-arm64` in `RESCUE_BUILD`) passed bko-rescue's own tests,
  or one failed them.  Since 2026-12-23 it writes production's set only with
  gate:rescue's valid, committed PASS too, with every file the layer is keyed
  on as at COMMIT: `RESCUE_PASS`, the word `testvm/test2/gate/rescue-pass
  COMMIT` prints on the controller (step 4 below).  Since 2026-12-24 that word
  carries the digest of COMMIT's sources (`t2lib/keys.py`'s `rescue_code`:
  rescue/ less tests/, abi/, the documents and `COMMIT`, and
  holt/src/json.rs), and production's set takes only builds of those:
  build-holt.sh records beside each binary, in `bko-rescue.code`, the digest
  of the tree that it built.  The script needs no git to compare them, an
  uncommitted edit matches no commit, and a build made at another commit
  counts where the sources are the same (its own tests too, which gate:rescue
  passed with COMMIT's).  No record, or another's, refuses the refresh and
  says what to build.  `RESCUE_UNTESTED=1` does without the PASS and the
  digest (not without `bko-rescue.built`: the build's own commit and tests),
  the user's override only.  Each copy must be the build that was checked, or
  the set keeps what it had.
- Every image build takes bko-rescue when the set has the platform, and
  warns when it hasn't (`make-img-bsd.sh`, `build-backotter-layer.sh` with
  the ELF-machine check and `bko-rescue --version` in the chroot, each
  `build.sh`'s `BINS` and install; a refresh adds or removes it, mode 755
  as a full build).  `img-one.sh` puts `./bko-rescue` in
  `bko-bin.sha256`, writes `bko-rescue.commit`, and checks
  `BKO_PLAN_RESCUE_BIN` (C10; `none` when the plan's host had no set);
  the provenance records `rescue_commit`.  `img-swap.tsv` lists it,
  optional, on every platform, so images without it keep their OS
  manifests (required since 2026-12-14: "Required on every image").
- The round: the builders' rescue-bin `SHA256SUMS` must match, as
  bko-bin's and holt-bin's do; `rescue_check` refuses the plan when a
  platform it builds has a bko-rescue without a bko-holt, a missing
  `COMMIT`, or a holt-bin commit that isn't rescue-bin's or an ancestor
  of it in the Mac's repository; a bko-holt without a bko-rescue is a
  warning in the plan.  A fan-out never refuses a host for bko-rescue,
  and ImgTest2's pin takes it when it can and is never stale for it.
- Checks: `bko-rescue`, `rescue-tty` (`--check-tty`) and
  `rescue-profile` (`--profile`: a rule naming a serial console, lines
  ascii) on all seven, each ok with a warning when the image has none;
  `mf bin:bko-rescue` in every manifest.
- `bincheck.sh --rescue DIR [--rescue-version V]`: abi of
  `freebsd/bko-rescue`, static of `linux/` and `linux-arm64/`, version of
  all eight; a missing one is a SKIP.  GateTest2 passes it since
  2026-12-09 (below).

RT9's gaps closed 2026-12-09 (code and unit tests; still no rescue-bin
filled and no image round):

- **Promotion.** `testvm/promote-bins.sh` carries `rescue-bin` among its
  sets (default all four): sha256 manifest, the image locks
  (`images/.lock-PLATFORM`, linux-arm64 among them), the round's refusal
  (`images/.round.lock`), `--dry-run`, `--sets`, and an arm64 host gets
  `linux-arm64/` alone, as holt-bin.  A source with no
  `PLATFORM/bko-rescue` promotes nothing and says so (not a failure); a
  source whose `SHA256SUMS` is missing or lacks a bko-rescue's line (a
  refresh cut short) goes nowhere, as `img_round.py` would refuse it.
- **Fan-out.** `stick/img-xcopy.sh` brings DEST's `rescue-bin/P` in line
  with an image that has a bko-rescue (bko-bin.sha256's line,
  `bko-rescue.commit`), as it brings `holt-bin/P`: this host's binary,
  refused when it is no longer the image's, checked on DEST under
  `images/.lock-P` and the set's flock, renamed in with its `COMMIT`, and
  DEST's `rescue-bin/SHA256SUMS` rewritten over the eight platforms.  An
  image without one leaves DEST's alone.  A bko-rescue that can't be
  brought along is a WARNING, never a failed platform (the image carries
  its own; still so after 2026-12-14, "Required on every image").  `img_round.py`'s `DEST_PY` reports DEST's rescue-bin, and
  `rescue_held` names a DEST whose `rescue-bin/P` is neither the plan's set
  nor the image's: it still takes the image, without its bko-rescue
  (`BKO_XCOPY_NO_RESCUE`, said in the round's output), so the copy can't
  roll it back.  The fan-out still never refuses a host for bko-rescue,
  and ImgTest2's pin stays never stale for it: with the fan-out carrying
  it, holders' pins now find it.  (Since RT13 too: no cell runs the pin's
  own, see "The +rescue cells".)
- **GateTest2.** `gate:bin:abi`, `gate:bin:static` and `gate:bin:version`
  pass `--rescue` with the host's `~/backotter-work/rescue-bin` when it is
  a directory there.  facts_host.py's `rescue_bin` part gives its
  binaries by sha256 and their `COMMIT`s; layers.json's bins name
  `freebsd/bko-rescue` (abi), `linux/` and `linux-arm64/` (static) and all
  eight (version), keyed by that sha256 or `absent`, so a refreshed or
  promoted rescue-bin makes the three layers due.  version's expectation
  for each platform is `rescue/Cargo.toml`'s at its `COMMIT` in the run's
  checkout, written into `expect.tsv` (bincheck.sh reads a
  `rescue/PLAT/bko-rescue` line before `--rescue-version`); a missing
  bko-rescue is a SKIP, one the host has must PASS (no expected version,
  no `COMMIT` or no result line FAIL).  No agreement rule across
  platforms: each is held to its own commit.  The `rescue` layer
  (gate:rescue, built 2026-12-23: bko-rescue's own tests, "Testing"
  below) is a different check and doesn't cover this.
- Tests: `test_rescue_bin.py`'s PromoteRescue, XcopyRescue, FanoutRescue,
  GateFacts, GateKeys, GateRun and BinCheckExpect.
- Tests: `testvm/test2/tests/test_rescue_bin.py`.

### Required on every image (2026-12-14)

The user, 2026-12-14: "Ship bko-rescue from now on."  bko-rescue goes on
every rescue image, as bko-holt does, ahead of RT13.  It is still a tool:
the console is still the old menu, and RT13's launchers stay unbuilt.
(RT13 built them 2026-12-19: see "What RT13 built".)

- **Builders.** `build-backotter-layer.sh` (amd64 and arm64 alike) and
  `make-img-bsd.sh` refuse a build, before anything is made, when the
  set has no `PLATFORM/bko-rescue`; each `build.sh` installs it
  unconditionally, and a refresh of a parent from before (one without it)
  adds it (its path is on the swap list, so the parent's OS manifest is
  unchanged).  `img-one.sh` refuses (exit 5, nothing moved) a
  `rescue-bin/P` with no `bko-rescue` or no `COMMIT`, and always writes
  the `./bko-rescue` line and `bko-rescue.commit`.  `img-swap.tsv`'s
  bko-rescue rows are no longer optional.
- **Checks.** The seven `checks.sh` (and Linux's `replug-checks.sh` and
  `toram-repo-checks.sh`) FAIL `bko-rescue`, `rescue-tty`,
  `rescue-profile` (and `save-pending`, `pending-on-stick`,
  `pending-waits`) on an image without one.  An image built before this
  fails its boot checks and ImgTest2 from now on.
- **The round.** `img_round.py` refuses a plan whose reference has no
  `rescue-bin/SHA256SUMS`, or no bko-rescue for any of the seven platforms
  (`rescue_missing`, whatever the plan would do with the platform), or
  whose facts give no commits (an older stick/); `rescue_check` refuses a
  built platform with bko-holt and no bko-rescue instead of warning.
- **Publish.** `img_publish.py` doesn't publish an image whose provenance
  records no `bko-rescue` or `rescue_commit`; `img-publish-host.sh` needs
  `bko-rescue.commit` and the `./bko-rescue` line.
- **Promotion.** `promote-bins.sh --sets ...rescue-bin...` FAILS the
  rescue-bin set (the other sets still go) when the source has none.  With
  no `--sets` it says `rescue-bin: NOT PROMOTED` and isn't a failure, so a
  routine bko-bin or holt-bin promotion's exit status speaks for those
  (the builds and the round refuse a platform without bko-rescue anyway).
- **Left lenient, on purpose.** `img-xcopy.sh` still only WARNS when it
  can't bring DEST's rescue-bin in line (the image carries its own;
  DEST's set only feeds a later build there), and ImgTest2's pin is still
  never stale for bko-rescue (no cell runs it from the pin; an image's own
  needs a PASS at its sha256 since 2026-12-23: "The +rescue cells").  GateTest2's
  `gate:bin` layers still SKIP a host without a rescue-bin (they check a
  host's sets, not an image); making that a FAIL is the user's call, and
  `gate_judge.py` and `bincheck.sh`, which still say "optional until
  RT13", are judge and harness inputs of every gate layer: rewording them
  re-keys those cells, so they wait for that call.
- **The round refuses all seven.** `rescue_missing` refuses the whole plan
  when any one platform's rescue-bin lacks bko-rescue, even a plan that
  would build only another platform: a guest that can't build bko-rescue
  (haiku6 hanging, say) holds up every round until it is fixed.  A choice,
  not a bug: every image carries it, and a set missing a platform is a
  refresh to finish first.
- **linux-arm64.** Required too: bko-holt is, and the arm64 layer is the
  same builder.  arm64 images have no `img-one.sh` path, and nothing
  automated builds one (HoltTest2ARM's rescuer is `make-rescuer.sh`'s), so
  nothing scripted breaks; but the next by-hand arm64 layer is refused
  until its rescue-bin has `linux-arm64/bko-rescue`, and none has ever been
  built.  On Bigfoot (the only arm64 build host):
  `HOLT_CRATE=rescue testvm/holttest1d/build-holt.sh linux-arm64` with
  `~/backotter-work/rescue-src` made by step 4's `git archive` below, of the
  commit of the holt-bin the layer takes (or, if that has no
  `rescue/COMMIT`, a later one), then `stick/img-refresh-rescue.sh COMMIT linux-arm64` with
  `RESCUE_BIN` naming the rescue-bin beside that `BKO_HOLT_BIN` (the layer
  reads `$(dirname BKO_HOLT_BIN)/rescue-bin`).  That set is Bigfoot's own
  and touches no amd64 builder.  Carrying linux-arm64 in the farm's set
  instead (as holt-bin's `linux-arm64/` would be, the user's promotion) is
  more: copy the binary, its `bko-rescue.abi.txt`, its `bko-rescue.built` and
  its `bko-rescue.code` into an amd64 build host's
  `/bkoscratch/rescue-build/bin/linux-arm64/`, ask for gate:rescue's PASS on
  the controller (`testvm/test2/gate/rescue-pass COMMIT` prints it as one
  word), run `RESCUE_PASS=WORD img-refresh-rescue.sh COMMIT linux-arm64` on
  that host (without the word it refuses there: a build host has no ledger;
  it rewrites that rescue-bin's `SHA256SUMS`), then
  `promote-bins.sh --from THAT --sets rescue-bin all`, or the next round
  refuses the builders' differing sets (C1, C7).

**Merge order.**  Every image built before this lacks bko-rescue, and the
seven `checks.sh` are tests-digest inputs, so from the commit that lands
this on a branch, every ImgTest2 and ImgTest2All cell is due and FAILs
until the first round has built new images.  That reaches the Mac's
BkoTest2All and CarpetBeater, and Bigfoot's og1/og2 branches, which merge
`origin/main` at each cycle start.  So: merge it into `main` only right
before that first round, and tell running test loops that those FAILs are
expected (no fixer).  The builders' files changed too
(`build-backotter-layer.sh` and `make-img-bsd.sh` are base inputs), so no
image can be reused or refreshed: the first round is a full build of all
seven platforms.

**The first image round after this** runs on Bigfoot (`linux-og`, the
image controller) under its farm claim, as every round does: the branch
head with `origin/main` merged in (clean) and pushed, HoltTest2 PASS at
that head (the round's prerequisite).  No host has a rescue-bin yet, so
before `img-round.sh`, holt-bin and rescue-bin are both refreshed from the
head's commit on one build host and promoted together; holt-bin goes
first, so the shipped bko-rescue has every bko-holt it needs
(`RESCUE_HOLT_FLOORS`), and `rescue_check` sees one commit for both:

    # 1. sync the round's hosts, from the primary checkout on Bigfoot's og branch (never a worktree)
    cd ~/git/backotter
    FARM_CLAIM_OWNER=linux-og testvm/sync-hosts.sh $(. testvm/hosts.sh && hosts_names --role build --arch amd64)

    # 2. the commit and holt CODE, from the clean worktree detached at the same head
    cd ~/backotter-work/loop-wt
    read -r C CODE < <(testvm/rescuegrind/rg holt-code HEAD)
    N=$(testvm/pick-host --reserve 3 4 --guest freebsd14 --guest netbsd11 --guest openbsd8 \
          --guest dragonfly6 --guest omnios58 --guest haiku6 --field name)    # a hosts.json name
    H=$(. testvm/hosts.sh && hosts_get "$N" ssh)                               # its m@HOST.local

    # 3. bko-mondo at C (since 2026-12-27; the Linux image carries it, mondo-unpack.md, "In the rescue
    #    image"), then holt-bin at C, from HoltTest2's build of CODE on N (refused if N has no
    #    holt-bin/CODE, or no bko-mondo of C)
    git archive --add-virtual-file="COMMIT:$C" "$C" LICENSE mondo holt/src |
        ssh "$H" 'd=backotter-work/mondo-src && rm -rf "$d" && mkdir -p "$d" && tar -x -C "$d"'
    ssh -n "$H" "HOLT_CRATE=mondo backotter-work/testvm/holttest1d/build-holt.sh --reserved mondo-${C:0:8} linux &&
        backotter-work/stick/img-refresh-holt.sh $C $CODE"

    # 4. bko-rescue at C for the seven, then rescue-bin; any failure stops before the refresh
    P=$(testvm/test2/gate/rescue-pass "$C")   # gate:rescue's PASS; none: t2 GateTest2 rescue, then this again
    git archive "$C" rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue |
        ssh "$H" 'd=backotter-work/rescue-src && rm -rf "$d" && mkdir -p "$d" && tar -x -C "$d"'
    ssh "$H" bash -s -- "$C" "$P" <<'EOS'
    set -euo pipefail
    C=$1 P=${2:?no gate:rescue PASS}
    for p in linux freebsd netbsd openbsd dragonfly illumos haiku; do
        HOLT_CRATE=rescue ~/backotter-work/testvm/holttest1d/build-holt.sh --reserved "rescue-${C:0:8}" "$p" </dev/null
    done
    RESCUE_PASS=$P ~/backotter-work/stick/img-refresh-rescue.sh "$C" linux freebsd netbsd openbsd dragonfly illumos haiku </dev/null
    EOS

    # 5. both sets from N to every other enabled amd64 host (all: chopin included when N isn't it)
    testvm/promote-bins.sh --from "$N" --sets holt-bin,rescue-bin all

    # 6. (since 2026-12-23, "The +rescue cells") each platform restored by the new bko-rescue, before the
    #    round: due from the refresh, ~62 guest-minutes; ImgTest2 refuses the new images without these PASSes
    testvm/test2/t2 HoltTest2 debian13+rescue freebsd15+rescue netbsd11+rescue openbsd8+rescue \
        dragonfly6+rescue omnios60+rescue haiku6+rescue

Step 4's script comes on bash's stdin, so every command in it takes
`</dev/null`: one that reads stdin would eat the script's later lines.  On
2026-12-15 the builds' guest ssh (vm_ssh, no `-n`) took the
img-refresh-rescue.sh line, which never ran, and the ssh exited 0.
build-holt.sh now reads no stdin at all; the redirections stay for any
other command put there.  rescue-pass runs on the controller, which has
the commit's git and t2's merged ledger; N has neither, so its answer goes
along.

No older build can pass for C's: build-holt.sh removes a platform's last
binary, its records and any older target/ before it builds, and img-refresh-rescue.sh takes
only builds of C's sources, by the digest recorded of the tree they were
built from (until 2026-12-22 step 4 cleared each platform's itself, and
nothing compared the commit or the sources).  The archive carries
`testvm/rescue` and the word list for bko-rescue's own tests, which the
linux build runs: a failure there stops step 4.  linux-arm64 isn't needed for the round, which builds the
seven.  `img_round.py plan` then sees the same holt-bin and rescue-bin on
every builder and plans a full build of every platform.

RT13, bko-rescue as the console:

| File | Change |
|---|---|
| `stick/layer/usr/lib/backotter/console`, `stick/bsd/console`, `stick/haiku/console` | become launchers: on serial, `stty rows 24 columns 80` when the size is 0 0; run bko-rescue (not `exec`), then `stty sane`, in a loop; after three failures in a row, today's menu, so a shell stays reachable; pick the largest font that leaves 80x24 where there is a tool for it (*Check* per platform) |
| `stick/illumos/on-tty` | the serial size (or left to the launcher) |
| `stick/haiku/on-serial.py` | the pty's window size, 80x24 (`TIOCSWINSZ` from Python's own modules) |
| `stick/boot-test.py`, `testvm/holttest1d/img-boot.py`, `testvm/test2/tests/test_holt_img.py` | the new first screen as a second `MENU` pattern beside the old one, so older images still work (D7).  The keys line is written as one run with one attribute, so its text is contiguous in the raw byte stream and a regex finds it |
| `testvm/realworld/rw1a-qemu.py`, `testvm/rescuegrind/l1.py` | the first screen on to a shell: rw1a's `to_shell`, L1's `keyboard-shell` (`shell_keys`) |
| `stick/layer/usr/local/bin/bko-store`, `rescue/src/app/scan.rs`, `rescue/src/app/sys.rs` | a scan's folder per console (`--base`, `BKO_STORE_BASE`), no other scan's mounts read; a killed job's child waited for 5 s at most |
| `stick/config-partition/README.txt` | the shell for `--boot-default`: bko-rescue's `s` |

The getty and SMF setups don't change: they still run `console`, which
keeps OpenBSD's `console-screen` and `console-serial` checks true.

## Testing

| Layer | Exists | New |
|---|---|---|
| Header test | none | `rescue/abi/abi.c` and `--abi`, in every build guest and `freebsd15` (RT1, RT3) |
| Unit tests | holt's `cargo test` pattern; `gate:holt` | `cargo test` of `keys`, `text`, `profile` (a table of OS, tty, TERM and locale cases), `screen` (diffs), each widget (RT4-RT7) |
| Golden screens | holt's golden plans (`BKO_HOLT_GOLDEN=check\|report\|bless`) | `tests/screens/*.txt`, every widget and dialog at 80x24, in UTF-8, DEC and ASCII, colour and mono; `BKO_RESCUE_GOLDEN` the same three ways (RT5, RT6) |
| Byte streams | none | `tests/bytes/`: a full frame and a gauge step per profile; a checker that every sequence sent is in that profile's set, never `38;5`, `48;5` or a query; the byte budgets (RT5) |
| Fuzz-style | none | inside `cargo test`, no cargo-fuzz (it needs crates and nightly): a small xorshift generator feeds random bytes, split at random points, with timeouts at random moments, to the key decoder (never panics, consumes everything, back to rest within 32 bytes), random strings to `clean` (no control byte out, width equals length, caps hold), truncated and mutated fixtures to the JSON caps, and lines to plain mode's reader.  100,000 cases a run; `BKO_RESCUE_FUZZ=N` for long runs (RT4, RT8) |
| App logic | none | the `Scripted` Ui: each screen's flow, Back from every step, every failure path (RT11, RT12) |
| pty runs | Python's stdlib `pty`, used by `on-serial.py` | `testvm/rescue/screen.py`: an interpreter of exactly the sequences bko-rescue sends, which fails on anything else and dumps the screen in the golden format; `drive.py`: bko-rescue on a pty of a set size, scripted keys, waits on screen text; `fake-bko-holt`: replays a scenario directory (argv to stdout, stderr and exit; `load --json` streams events with delays) and checks the key files it's given (0600, 0700 directory, no newline, removed after) (RT8) |
| Image checks | boot-test.py and checks.sh | the three checks above on every image (RT9) |
| Spike | qubes-drive.py's `shot`, console-type.py's `sendkey` | `testvm/rescue/spike.py`, kept for each new platform release (RT3) |
| Whole machines | HoltTest1, `HT_VARIANT=img` (img-boot.py) | `HT_VARIANT=rescue`: the image as the rescuer, and bko-rescue driven over the serial console instead of `bko-holt load` over ssh: plain mode, then full screen through `screen.py`; every platform (RT14); plain mode is HoltTest2's `GUEST+rescue` ("The +rescue cells") |

Where they run: `cargo test` and the pty runs on a Linux farm host, in RAM,
as `gate:holt` does: `gate:rescue`, a layer of GateTest2 and SweepTest2
since 2026-12-23 (`testvm/test2/gate/rescue-test.sh`: the MSRV check, cargo
test, the build and the three pty tests, each judged by itself), due
whenever a file they read changes in a commit.
The fixtures for RT8 are written by hand from ui.md's examples, and recorded
again from real runs once RT10 lands.

On the Mac, for development only (approved 2026-12-09): ffi.rs has a
`target_os = "macos"` family (aarch64 and x86_64) from the macOS SDK's
headers: 4.4BSD's termios with `unsigned long` flags and speeds (72
bytes, c_cc at 32), TIOCGWINSZ and PENDIN as the BSDs', `nfds_t` an
`unsigned int`, and statvfs's `f_bavail` a 4-byte `fsblkcnt_t` at 24.
The header test runs there and agrees (54 facts, 10 symbols; check.sh
drops Mach-O's leading `_`), and the x86_64 SDK gives the same facts.
`Os::MacOs` has no row in the profile table: its `ttysNNN` ptys take the
ssh rule.  `cargo test`, the goldens, the byte streams, the fuzz-style
tests and the three pty runs pass there.  The pty tools (drive.py's
`pty_traits`, 2026-12-20) find by trying this kernel's ptys, not by its
name, what 4.4BSD's do (macOS, FreeBSD, and so OpenBSD, NetBSD and
DragonFly): a pty revoked when its session leader exits (its settings
then read from the master) and a typed ^D echoed as `^D` and two
backspaces; and every kernel's read comes in pieces (1 KiB on macOS,
about 2 KiB on FreeBSD, 4 KiB on Linux), so a read takes what follows at
once.  FreeBSD also throws away a revoked pty's unsent output, so
bko-rescue, as its session's leader, drains its terminal before it exits
(`tty::drain_if_leader`): `--profile`'s lines were lost now and then, the
run got the default rules, and demo-test failed.  Nothing ships
for macOS (images, build-holt.sh, img-refresh-rescue.sh and bincheck have
no macOS entry), and the Linux farm run stays the reference
(rescue/README.md, "On the Mac").

## Dry run

Added 2026-11-24 at the user's request, so the program can be tried on a
real machine without any risk to its disks.

`bko-rescue --dry-run` goes through the real flow on the real machine: its
real disks, the real repository and its snapshots, and the real `plan`
with its matching, refusals, size offers and problems.  It never writes:

- **`plan` and `load` run without `--commit`, and `--erase` is never
  passed.**  `load` without `--commit` runs only what reads and prints what
  each writing stage would run (`holt/README.md`, "What load does").  The
  Restore screen ticks through those commands, shown as "would run", instead
  of running them.
- **It says so on every screen:** the title line reads `DRY RUN: nothing will
  be written`, and Review's button reads < Show what would happen > rather
  than < Restore >.  The serials are still asked for, so the real
  confirmation can be practised.
- **Two locks, independent of each other**, so a bug in the UI can't wipe a
  disk:
  1. Every bko-holt command line is built in one place
     (`app/holt_args.rs`), and in dry-run mode that place can't add
     `--commit` or `--erase`.  A unit test runs every screen's command
     through it in dry-run mode and fails on either flag.
  2. bko-rescue sets `BKO_HOLT_NO_COMMIT=1` in bko-holt's environment.
     bko-holt itself then refuses `--commit` with an error (exit 2) before
     doing anything, so the lock holds even if the first one has a bug.
     This is a small change in holt/, part of RT10.
  (`holt-json.md` found that "`--erase` is never passed" doesn't keep the
  machine's own disk safe today, since a disk with the layout's
  identifiers needs no `--erase`; its J6 and J19 propose passing `--erase`
  in the dry run and gating `--commit` on it in bko-holt.  The user
  approved both 2026-11-24: lock 1 now reads "never adds `--commit`";
  a dry run may pass `--erase`.)
- **The archiver isn't run to restore,** since there's nothing to restore
  into.  `rustic-bko snapshots --json` and the repository checks are, since
  they only read.  Since holt-json.md's open question 5 (built 2026-12-09,
  holt side 808c7215) the restore stage's archiver runs read-only as
  `restore --dry-run` into an empty directory of load's own, never a
  disk: the Restore screen shows its progress and, at the stage's end,
  "would restore N files, X GB", and Done says the same; a stick's
  bko-holt before it gives no figures and nothing is said of them
  (rescue-screens.md, "9. Restore" and "10a. Done").
- **Where it runs:** on the stick, from a "BackOtter rescue (dry run)" GRUB
  entry on Linux (RT13), or `--dry-run` from the first screen's shell
  elsewhere; or on an installed Linux system with `sudo bko-rescue
  --dry-run`, which needs root to read the disks as bko-holt does.
- **Not the same as `--demo`** (RT8): `--demo` replays recorded sessions
  through the fake bko-holt and needs no real disks or repository.  It's the
  way to see every failure and help screen; `--dry-run` is the way to see
  one's own machine.

## What RT1 and RT2 found

Built 2026-11-24 and tested on czerny (Debian 13, glibc, Rust 1.85.1).
The other six families are only compiled declarations until RT3.

- **Linux's header test passes:** 45 facts and 6 symbols agree with the
  glibc headers, for a debug and a stripped release build.  It catches a
  wrong constant (a diff), a wrong ioctl request type (abi.c then fails to
  build: it redeclares `ioctl` with ours) and a renamed symbol (`nm -P`).
- **Haiku R1/beta6's termios**, read from its `headers/posix/termios.h` at
  the `r1beta6` tag: `tcflag_t` is 16 bits, `speed_t` 32, and each speed
  is split into 16-bit halves between the flags: `c_iflag, c_ispeed,
  c_oflag, c_ospeed, c_cflag, c_ispeed_high, c_lflag, c_ospeed_high,
  c_line`, two padding bytes, `c_cc[11]`: 30 bytes.  The flag offsets are
  still 0, 4, 8 and 12.  TCSANOW is 1, TCSADRAIN 2, TIOCGWINSZ 0x800c,
  VMIN 4, VTIME 5; `nfds_t` is `unsigned long`; SIGHUP 1, SIGTERM 15.
- **Haiku's C `ioctl` is a macro** over `__ioctl(fd, cmd, arg, size)`
  (size 0 for three arguments).  That is one of the shim's triggers, but a
  declaration of `__ioctl` itself does it, so no shim: ffi.rs declares and
  calls `__ioctl`, and `--abi` names it, so the header test checks it.
- `poll` is never restarted by glibc's `signal()`: SIGTERM and SIGHUP end
  the spike at once with 143 and 129, and the settings come back.  The
  250 ms poll tick would notice the flag anyway, restarted or not.
- An undiffed full frame is about 4 KB in UTF-8 colour (3.6 KB in DEC or
  ASCII): the budget RT5's diffed redraw has to keep.  The gauge's own
  updates are 29-39 bytes in every profile (figures first, then only the
  bar's new cells, then the attributes back).
- czerny has no clippy for any of its toolchains (1.85.1, 1.91.0, 1.94.1,
  nightly), and no Debian cargo in `/usr/bin`; 1.85.1 is rustup's.  So
  RT1-RT2 had no clippy run; the lints are in Cargo.toml for when one is.
- The first profile table gives DragonFly's syscons and illumos's tem
  every fallback (one SGR parameter each, the cursor parked, clearing with
  spaces) until RT3 says what they take; illumos's tem is ASCII until a
  sign of the framebuffer is found.  An illumos `console` with TERM
  `sun-color` is the screen, any other TERM the serial console.

## What RT4 and RT5 found

Built 2026-11-24 on czerny (Rust 1.85.1), before RT3, so the profile
table is still provisional.  Tested by `cargo test` (96 tests, the
fuzz-style ones at 100,000 cases and once at 2,000,000 in release), the
pty test and the header test.

- **The table is data:** `profile::TABLE`, one row a console, each with
  its line style, colour, capability flags, Esc timeout and redraw
  period.  RT3's findings are one-row changes.  A test checks no row is
  hidden by one above it.
- **Esc timeouts (est., RT3 measures):** 100 ms on screens and over ssh,
  250 ms on serial lines and unknown consoles.  The full redraw while a
  dialog waits: 60 s, 300 s on a serial line at 19200 baud or less
  (`profile.rs`'s `SLOW_BAUD`; the line's output speed from tcgetattr,
  `ffi::out_baud`, never the tty's name, since open question 2: an older
  DragonFly stick's 9600-baud `ttyd0` keeps it, a newer one's 115200 doesn't).
  `--profile` prints both (`esc`, `refresh`), and the line's `speed`.
- **A new file, `term/event.rs`:** the poll loop the plan gave the
  widgets' runner.  It gives keys (a lone ESC as Esc after the timeout,
  measured from the last byte), resizes (the size read every 250 ms even
  while keys keep coming), ticks the caller asks for, signals and
  hang-ups.  Each key carries the number of the read it came in, so a
  widget can tell keys that came together (Alt+key, a paste); the spike's
  password card needed that, and now runs on this loop.  `Term` bundles
  the signal handlers, raw mode and the loop.
- **The decoder** also takes SS3's old modifier form (`ESC O 5 A`) and
  keypad Enter (`ESC O M`), for a keypad left in application mode.
- **SGR is sent as changes:** adding bold or reverse, or changing a
  colour, needs no `0`; only taking one away does (22, 27, 39 and 49
  aren't in the set).  It saves 2 to 4 bytes a change.
- **Diffs compare looks, not cells:** a space in another foreground or
  in bold looks the same, so it isn't sent, and a space never switches
  attributes for that alone.  Spaces leave DEC's charset on.
- **Clearing:** a full redraw at exactly 80x24 writes every cell anyway,
  so `ESC [ 2 J` isn't sent then.  The first frame, a resize and
  foreign output (`Screen::written_over`) do clear first where the
  console clears: the last cell is never written, so only a clear
  empties it of a prompt or a kernel message.  Where the console
  doesn't clear, that one cell may keep it.  On a bigger terminal the
  margin is left to the clear only when it is plain (mono); in colour
  it is written as background spaces, since consoles clear in
  different colours.
- **DEC off at every full frame:** in the DEC profile a full frame
  starts with `ESC ( B` whatever bko-rescue thinks the charset is, so a
  terminal left with DEC on (a killed bko-rescue) shows letters again.
- **Signals after the full screen:** dropping `Term` gives SIGHUP and
  SIGTERM their default action again (`signal(sig, SIG_DFL)`), and
  raises one that came and wasn't taken, so they still end the program
  after the full-screen part.  The app keeps them caught
  (`tty::keep_signals_caught`): its session's files are wiped first.
- **Budgets, the sample screen (title, box with shadow, wrapped text, a
  framed list, a gauge, buttons, key line), all 12 profiles:** full
  frames 2.1-3.4 KB (UTF-8 colour 3,368 bytes, 3.5 s at 9600 baud); a
  gauge step 28-38 bytes; a move of the list's selection 151-160.  The
  first gauge step after a full frame pays for one whole attribute
  change, 27-47 bytes, so the 40-byte budget holds for the steps after
  it, the first is held to 50.  The gauge budget assumes no cursor to
  park: on a console that can't hide the cursor, a focus elsewhere costs
  each step a move back (about 8 bytes, 45 in all).  rescue-screens.md's
  Restore screen has no focus while the gauge runs, so RT6 keeps it so.
- **The byte checker** (`testkit::Checker`) also keeps a model of the
  screen.  Random walks of drawing, resizes and full redraws, in every
  profile, check each frame's bytes are allowed and that the screen then
  shows the canvas.
- **The golden dump** has a legend after the attribute rows: fixed
  letters for the palette (`b` background, `d` dialog, `D` its focus, `r`
  reverse, `s` shadow, `p`/`P` plain), digits for any other attribute.
- **`Clean`:** caps count characters (a problem's text is 2,048), and a
  string cut by a cap or to fit ends in `>`.  `Clean::ours` is for our own
  strings, checked unchanged in debug builds.  `wrap` keeps the spaces
  between words on a line (two after a full stop stay two), and cuts a
  word longer than the line every line's width, so a serial or a path is
  shown whole.
- Still no clippy on czerny, so none ran; the lints are in Cargo.toml.

## What RT6 and RT7 found

Built 2026-11-24 on czerny (Rust 1.85.1).  Tested by `cargo test` (164
tests: goldens of every widget in every line style, colour and mono, in
`tests/screens/w-*.txt`; each widget's bytes in all 12 profiles; key
handling per widget and through the runner on a fake terminal; random
keys into every widget and random bytes into plain mode; `Secret`'s
zeroing), and the pty test, which now runs `--demo` through every page
in full screen and in plain mode.

- **The `Answer` enum grew** two cases beside Ok, Back, Shell and Quit:
  `Button(n)` for a dialog's other buttons (< Type a location >, <
  Keyboard >, < Cancel >), each with its letter, and `Plain` for `P` on
  the first screen and `p` on the too-small notice.  Each dialog takes a
  `Vec<Button>`; a button's `Act` is Ok, Back, Shell or Other(n).
- **Letters are commands only,** as rescue-screens.md's Conventions say:
  the menu's "a letter jumps to the next item" (the Widgets table) isn't
  built.  The radio list's choice follows the focus; Space does nothing.
  A radio list can start with nothing chosen, and OK then says why on
  the notice row above the buttons, each time it is pressed.
- **Esc** is Back only where there is a Back button, and closes a text
  view.  Enter on a list, field or view presses the dialog's OK.  Left
  and Right move between buttons when one has the focus.
- **The key line** is made from the dialog when the caller gives none:
  the arrows, Tab, Enter's button, each button's letter, Esc, and the
  first screen's `L`, `C` and `P`.  Too long for the row, the arrows'
  words go, then Tab's.  "Enter:" names what Enter presses now: the
  focused button, or the dialog's OK from a list, field or view.  So
  "Stop the restore?" with the focus on < Keep going > says "Enter: Keep
  going", and it follows Tab, Left and Right.
- **The layout** keeps each list's and the view's least rows (3, or
  fewer when shorter) before text gets any.  Text past what is left is
  cut, its last line ending in `>`.  So a long problem text above a list
  never pushes the list over the buttons, the border or the key line.
- **Scrolling a list by a row** redraws every row: under 1200 bytes, not
  the 200 that "Screen buffer" plans for a move.  A move that doesn't
  scroll stays under 200, and the test checks both.  At 9600 baud
  (an older DragonFly stick's serial line; 115200 since open question 2)
  a scrolling step is about 1.25 s.  Kept as
  Whiptail does it, a row at a time; paging instead is the fix if RT3's
  serial runs find it too slow.
- **The insertion point** in a text or password box is one cell left
  out of the focus's reverse video, so it shows where the console hides
  the cursor too; where it can't, the cursor is parked there.
- **The gauge's bar is 40 cells,** not the mock's 62: with one SGR
  parameter each (the fallback profile) a 5 % step of a 62-cell bar took
  40 bytes, over the budget.  At 40 cells every step is under 40 bytes in
  all 12 profiles, the first one under 50.  The timer beside its line
  adds a few bytes once a second.
- **The runner** takes events through an `Io` trait (`Term`, or a fake
  in the tests).  It redraws in full at each new dialog and every
  `refresh_s` while one waits, and draws the too-small notice (D10)
  whenever the terminal is under 80x24; Enter there measures again.
- **`Secret`** is 1 KiB in one box, never grown; Backspace takes a whole
  UTF-8 character and zeroes it; drop zeroes it all with volatile writes
  and a fence (the only unsafe code outside ffi.rs).  A test checks it
  has no Debug.  `write_file` makes a 0600 file with O_EXCL, no newline,
  in a directory `ram_dir` made 0700 (an existing one with group or other
  bits, or a symlink, is refused).  A write that fails removes the
  file.  The scripted Ui's `Reply::Secret` prints as `Secret(<n
  bytes>)`, and its bytes are wiped once copied into the `Secret`.
- **Plain mode** reads a password with echo, ICANON and ISIG off
  (`tty::Quiet`), byte by byte into the `Secret`: Backspace, Ctrl-U and
  Ctrl-C (quit) are its own.  Elsewhere ISIG stays on.  While echo is
  off, SIGHUP and SIGTERM are caught: the read gives up, the settings go
  back, and then the signal ends the program (a shell sees 143).  The pty
  test sends SIGTERM at the password prompt.  An empty line
  where text is typed shows the other choices and `t) type it again`.
  Buttons get their letter, else b, s or o, else the first free letter
  of the label.
- **`--demo` is a first cut** (RT8's file, `src/demo.rs`): every widget
  in a row, Back a page back, `P` or the too-small notice's `p` going on
  in plain mode at the same page.  RT8 adds the fake bko-holt.
- Not built: a way for the runner to hand the terminal to a shell and
  take it back (`Answer::Shell` is the app's, RT11), and the dry-run
  banner (RT12).
- Still no clippy on czerny, so none ran.

## What RT8 found

Built 2026-11-24 on czerny (Rust 1.85.1, Python 3.13).  Tested by `cargo
test` (177 tests), `pty-test.py`, and `demo-test.py`, which drives
`--demo` through every widget with `drive.py` in full screen (UTF-8
colour, DEC mono, ASCII on `vt220`) and plain mode, against the fake
bko-holt, with 36 golden screens in `testvm/rescue/screens/`.  The long
fuzz runs: every fuzz-style test at `BKO_RESCUE_FUZZ=5000000` and at
`50000000` in release (5 min on czerny), with no failure.

- **`screen.py`** is `testkit::Checker` again in Python, for a real pty's
  bytes: a sequence or a UTF-8 character may be split across reads, so
  it waits for the rest.  `drive.py` runs `--profile` first, with the
  same options, environment and pty size, and holds the screen to that
  profile's line style, colour and caps.
- **Its dump** is `Canvas::dump`'s form, but a space that isn't reverse
  takes the plain letter for its background (`b`, `d`, `s`, `p`).  The
  diffed redraw doesn't resend a space whose foreground or bold alone
  differ, so those depend on what was drawn before; comparing them would
  make the goldens depend on the order of frames.  The terminal's last
  cell is never written, so it dumps as `p`.
- **The fake's events** are ui.md's form, written by hand and marked
  provisional, in four scenarios: a whole restore, a failed boot stage,
  one that stops for a minute (Cancel and signals), and a schema 2
  `start`.  They are to be recorded again from real runs after RT10.
- **The fake checks** each `--key-file`/`--password-file`: an absolute
  path to a regular file, 0600, ours, in our own 0700 directory, not
  empty, at most 1 KiB, no newline, its text in neither argv nor the
  environment; and it refuses `--commit` under `BKO_HOLT_NO_COMMIT=1`.
  A watcher it leaves behind logs whether each key file is removed after
  it exits.  Its log has a key's SHA-256, never its text.
- **`--demo` runs nothing without `--holt`:** its restore page then says
  so.  With `--holt`, it runs that program with `load demo-system.json
  --json --through close --key-file sda3_crypt=FILE`, never `--commit`,
  and with `BKO_HOLT_NO_COMMIT=1`.  A `start` of an unknown format or
  schema, a `start` with `commit: true`, or events that don't parse stop
  the fake at once.
- **The demo's key directory** is a new one under `$TMPDIR`
  (`bko-rescue-demo-PID-N`), made by bko-rescue itself with mode 0700,
  never one already there: `secret::ram_dir` accepts an existing 0700
  directory without checking its owner, which is safe in root's
  `/run/bko-rescue` but not in `/tmp`.  RT12 should check the owner too
  (one `geteuid` for the FFI table) or make the directory fresh.
- **The demo follows the events file** as RT12 will: stdout to a file,
  read each tick 64 KiB at a time and at most 4 MiB a tick, stderr to a
  second file for Raw output.  The fake is a child here, in a process
  group of its own, killed on Cancel, a signal or a panic; RT12's load is
  detached.  The key file goes as soon as the child is reaped.
- **Signals while the fake runs** (review): in plain mode nothing caught
  SIGHUP, SIGTERM or SIGINT, and ISIG is on, so any of them, Ctrl-C
  included, ended bko-rescue at once and left the key file, the events
  and the fake running.  The restore page now catches SIGINT, and in
  plain mode SIGHUP and SIGTERM too, while the fake runs.  Plain mode's
  reads wait in poll and give up when a caught signal is pending; the
  page drops the Run (the fake killed, the files and directory gone),
  then puts the default actions back and raises the signal again.  The
  full screen's `Term` still takes SIGHUP and SIGTERM itself, and now
  SIGINT from outside too while the fake runs.  `drive.py` and
  `pty-test.py` make the pty the program's controlling terminal, so
  Ctrl-C and a hang-up send real signals; `demo-test.py` checks SIGTERM,
  Ctrl-C and a hang-up in plain mode against the fake's log.
- **The fake's argv and environment check** looks for the key's text as
  a whole argument, a NAME=PATH's PATH or a whole value, and inside
  values only for keys of 8 bytes or more: "e" is in "--key-file" by
  chance.
- **Stop the restore?** takes Esc as Keep going (`Question::esc_no`,
  shown as "Esc: keep going"), and a run that ended while it was asked
  says how it ended rather than "Stopped".
- Still no clippy on czerny, so none ran.

## What RT3 found

Run 2026-11-24 from main at ea360c4, through pick-host and `cmp-run.sh
--reserve` on chopin, cinqcent and choubox (Bigfoot for linux-arm64): the
build and the header test in each platform's build guest, then spike.py on
each platform's `--test` rescue image (images of 2026-11-21, 5d639bf) in
BIOS and UEFI, on the serial line, the screen and ssh.  Every PNG was read.
The findings were folded in the same day: the table, PENDIN, OpenBSD's
display type, the styles `L` cycles through, and the spike's gaps.

**Builds and the header test.**  Every family's ffi.rs compiled the first
time, with no warning and no change, and every header test passed.  No
shim trigger came up anywhere.

| Platform | Built on | Rust | Header test |
|---|---|---|---|
| linux amd64 | chopin | rustup 1.94.1, +crt-static | 47 facts, 7 symbols; static, so the imports can't be checked, but a dynamic build of the same tree checked them |
| linux-arm64 | Bigfoot | rustup 1.94.1 | the same, static and dynamic |
| linux, the floor | choubox | Debian's cargo 1.85.1 | 47 and 7 |
| freebsd | freebsd14 (14.5-p2) | packaged 1.98.1 | 46 and 7, imports checked (dynamic, as on all but Linux); the binary runs on the 15.1 image |
| netbsd | netbsd11 (11.1) | pkgsrc 1.96.1 | 46 and 7 |
| openbsd | openbsd8 (8.0) | packaged 1.98.1 | 46 and 7 |
| dragonfly | dragonfly6 (6.4) | packaged 1.98.1 | 46 and 7 |
| illumos | omnios58 (r151058) | packaged 1.100.0 | 44 and 7, once given gcc: omnios58 has no `cc` |
| haiku | haiku6 (beta6) | rust_bin 1.94.1 | 49 and 7, `__ioctl` among them |

- Debian's cargo is on choubox only (the plan's *Check*), so the 1.85
  floor build runs there.
- The builds reproduce: chopin's and cinqcent's Linux binaries, and two
  illumos builds in fresh guests, were byte-identical.

**What held on every console.**

- **Keys:** every key was decoded once and right on every console, the
  SS3 Down too, with no key split at 250 ms (serial) or 100 ms (screens and
  ssh).  The timeouts stay.  Haiku's Terminal sends SS3 arrows in both
  cursor modes (and Home and End as `ESC O H`/`F`).
- **Putting the terminal back:** `stty -a` the same after the quit and the
  panic (once PENDIN is left out, below), exits 0 and 101, the cursor shown
  again, and echo working, everywhere.
- **Bytes:** first frames of 3,570 bytes (ASCII mono), 3,769 (ASCII colour)
  and 4,045 (UTF-8 colour); gauge updates at most 29 bytes in mono, 35 with
  joined SGR in colour, 39 with one parameter each, so under 40 always.
  Every byte stream was one the profile allows (screen.py's strict replay).
- **Size:** only Linux's agetty sets its serial line to 80x24.  FreeBSD's,
  NetBSD's, DragonFly's and illumos's serial lines start at 0x0, Haiku's
  serial pty and Terminal at 80x25.  0x0 taken as 80x24 worked on all of
  them; RT13's launchers still set 80x24 where it is 0x0.
- **Locale over ssh (D13):** a LANG sent by SendEnv never arrived on
  Linux, FreeBSD, NetBSD, OpenBSD, DragonFly or Haiku; it did on illumos,
  whose sshd_config is ours followed by OmniOS's stock one.  Linux's and
  FreeBSD's sessions have `C.UTF-8` of their own, so ssh is UTF-8 there
  whatever the client's locale; the other BSDs' and Haiku's have none, so
  ASCII.  With LANG set in the remote command, the pty rule chose right
  everywhere.  Contrary to the plan, the Linux image accepts no LANG either
  (no AcceptEnv on the slim image, or pam_env over it: not determined).
- **PENDIN (a bko-rescue bug, fixed):** on NetBSD, OpenBSD and DragonFly
  ptys, `--check-tty` failed with "c_lflag is 0x200005cf, not 0x5cf", and
  spike.py's `stty -a` comparison saw `-pendin` become `pendin`.  4.4BSD's
  tty code sets PENDIN itself whenever a tcsetattr turns ICANON back on;
  the next read clears it.  The restore was exact (plain `stty raw; stty
  -raw` does the same); serial lines and screens passed only because their
  shells had left PENDIN set already.  FreeBSD's newer tty layer didn't show
  it.
- **Mono focus:** reverse and bold is readable everywhere but low in
  contrast on several consoles, because the console brightens the
  foreground before it swaps: the Linux VT (#555 on #AAA, about 3.2:1),
  wscons on both BSDs, syscons; and NetBSD's genfb in colour too (light
  grey on dark grey, 2.4:1).  tem, vgacon and Haiku's Terminal show no bold
  at all, so reverse alone carries the focus there.  Plain reverse was
  crisp on every one.  Left as it is: see open question 6.

**Per platform.**

- **OpenBSD.**  Serial (`tty00`, 115200, BIOS and UEFI): PASS, 36 of 36.
  The screen on VGA text (BIOS, `vga1`, 80x25): PASS, DEC lines
  continuous, colour right, SGR 30-37 on 40-47 with no blink, underline or
  stray reverse (OpenBSD's "Also").  **The screen on efifb (UEFI, 128x64):
  FAIL: every DEC line is a `?`.**  rasops's font has no glyphs for the DEC
  set (VGA text's CP437 font has them); UTF-8 is `â` garbage, ASCII clean.
  Real machines on UEFI, or on inteldrm, radeondrm or amdgpu, are rasops
  too, so ASCII will be the common case on real hardware.  The two are told
  apart by `WSDISPLAYIO_GTYPE` on the tty (`wsconsctl display.type`:
  vga-pci against efifb).  ssh (`ttyp0`): PASS once PENDIN was masked.
- **DragonFly.**  Serial (`ttyd0`, 9600): every check passed, but QEMU
  doesn't pace its UART, so the plan's "a full frame's time at 9600 baud"
  could only be computed: 3,570 bytes is 3.7 s a full frame on a real line,
  and card 1 with six keys about 12 s.  Usable but slow; open question 2
  stays (answered since: 115200, built 2026-12-09).  Typing at 960 bytes a second can't show sio dropping input.
  syscons (BIOS VGA text, and UEFI's framebuffer, which works with
  `--no-secure-boot`: the plan's *Check*): PASS in ASCII.  It takes joined
  SGR and `ESC [ 2 J`, but **prints `?25l` and `?25h` as text** (`25l`);
  cons25's own civis (`ESC [ = 1 S`) doesn't hide the cursor in QEMU
  either.  So the cursor is parked.  UTF-8 is mojibake and DEC prints
  letters; the VGA font's `|` is a broken bar.  ssh: FAIL from PENDIN
  alone.  Root's login shell is csh, which spike.py's commands didn't parse
  (fixed).
- **NetBSD.**  As the image starts them, the serial line and the screen's
  `ttyE0` have **no TERM**: getty with `lo=` (gettytab `bko.Pc`,
  `bko.serial`) gives its program an empty environment, so bko-rescue there
  would be in plain mode.  An image defect for RT13 (`:tt=wsvt25:` and
  `:tt=vt100:` in gettytab, or the launcher sets TERM).  With TERM from
  `/etc/ttys`: serial PASS; the screen on VGA text PASS (DEC, colour); on
  genfb (UEFI, 128x48) PARTIAL: `?25l` **leaves a frozen image of the
  cursor** where it was when hidden, redrawn whenever that cell is written
  (inside a dialog, on a real stick).  Parking works on both, so the row
  parks.  The genfb colour focus is the low-contrast one above.  ssh:
  PENDIN.  The `--test` image shows screen 1 (rc.d/wscons's root shell) at
  boot, not `ttyE0`'s menu, which rc.local adds without switching to it.
- **FreeBSD.**  Serial (`ttyu0`) PASS; the screen on efifb (UEFI, 160x50)
  PASS; ssh PASS.  The BIOS screen is vt(4) in true VGA text (80x25):
  PARTIAL, as UTF-8's horizontal lines show a 1-pixel gap at each cell's
  9th column, so they look finely dashed (corners and verticals are right).
  DEC draws the same glyphs with the same gaps and ASCII is worse, so the
  row stays UTF-8.  FreeBSD's stock spike.py run passed every check first
  time.
- **illumos.**  Serial (`term/a`) PASS; ssh PASS (the locale arrives).
  QEMU's BIOS boot is never VGA text by default: the loader sets a VBE
  framebuffer, so BIOS and UEFI both give tem on a 1280x800 framebuffer
  (127x43).  VGA text was reached by typing `framebuffer off; set
  os_console=text` at the loader's prompt.  **tem takes everything** (joined
  SGR, `?25l`, `ESC [ 2 J`) **and draws UTF-8 boxes in both modes**, CP437
  on VGA text, so the plan's sign telling the two modes apart isn't needed
  (one exists: `TIOCGWINSZ`'s pixel size is 0 on VGA text).  The provisional
  row (ASCII, every fallback) passed but parked a visible block cursor
  inside the focused button; a private build with UTF-8 and every cap passed
  every check in both modes.  DEC isn't supported: `(0` and `(B` print.
  Bold is invisible on the framebuffer; tem's 37 is light grey.  omnios58
  has no `cc` (check.sh now finds `/opt/gcc-14/bin/gcc`).
- **Linux.**  Serial (`ttyS0`) PASS; ssh PARTIAL only for D13 above.  The
  `--test` image's BIOS boot is bochs-drm fbcon (160x50), not the plan's VGA
  text; vgacon (80x25) was reached with `nomodeset` by a GRUB edit.  fbcon
  (BIOS and UEFI) and vgacon draw UTF-8 boxes continuously (CP437 on
  vgacon), colour, joined SGR, cursor hiding and `ESC [ 2 J`, and /dev/vcsu1
  read the key log back right at every step.  PARTIAL for two things:
  **DEC prints letters** (`lqqqk`; the Linux console ignores `ESC ( 0` in
  UTF-8 mode), so `L` gave broken boxes; and the mono focus above.  No
  spike on arm64: `ttyAMA0` stays *Check*.
- **Haiku.**  Serial (on-serial.py's pty) PASS; the Terminal (BIOS and
  UEFI) PARTIAL: UTF-8 and DEC draw the same glyphs, but vertical lines
  have 1-2 px gaps between rows (the font's line height), and bold doesn't
  show.  The "Also": a resize redraws promptly once the pty's size changes,
  but the Terminal itself takes 0.06-0.49 s to change it, so end to end it
  was 0.5-0.8 s, within 0.5 s in 3 of 9 tries.  Shrinking below 80x24 shows
  the too-small notice.  ssh (not in the plan's row): **FAIL: with LANG=C,
  UTF-8 lines**, because rule 3 skips Haiku's ptys and the Terminal's row
  matched any xterm TERM.  In one boot of five a notification (the
  bootstrap's `ssh-keygen -A`) took the focus from the Terminal, and the
  test's keys went to Tracker.

**What changed.**

- **The table** (profile.rs; `--profile` says each row's words):

| Console | Before | Now |
|---|---|---|
| Linux VT | UTF-8, every cap | the same; `L` skips DEC |
| NetBSD `ttyE*` | DEC, every cap | DEC, the cursor parked; `L` skips UTF-8 |
| OpenBSD `ttyC*` | DEC, every cap | VGA text (`WSDISPLAYIO_GTYPE` says vga-pci or ISA VGA): DEC, `L` skipping UTF-8; anything else, or the type unreadable: ASCII, `L` ASCII only |
| DragonFly `ttyv*` | ASCII, every fallback | ASCII, joined SGR, `ESC [ 2 J`, the cursor parked; `L` ASCII only |
| illumos's tem | ASCII, every fallback, with a VGA-text row planned | UTF-8, every cap, one row for both modes; `L` skips DEC |
| Haiku's Terminal row | UTF-8 | UTF-8 when the locale says so, else ASCII (the Terminal sets `LC_CTYPE=en.UTF-8`; ssh with no locale gets ASCII, as on the others) |
| FreeBSD, the serial lines, ssh | | unchanged |

  No row gets every fallback now; the fallbacks stay, tested, for the
  overrides and the spike.
- **`L` cycles only the styles the console draws** (each row's `draws`,
  printed by `--profile` as `draws utf8 dec ascii`).  Serial lines, ssh
  and unknown consoles keep all three, since the far end is unknown.
  `--lines` and `BKO_RESCUE_LINES` still force any style: a real console
  may do better than QEMU's.  The spike's own `l` still tries all three.
- **PENDIN:** ffi.rs names it (0x20000000) for the four BSDs as
  `KERNEL_LFLAG`, and `--check-tty`'s comparisons leave it out; abi.c
  checks the value.  Nothing else reads it.
- **OpenBSD's display type:** `WSDISPLAYIO_GTYPE` (`_IOR('W', 64, u_int)`)
  and `WSDISPLAY_TYPE_ISAVGA` and `_PCIVGA` in ffi.rs, checked by abi.c
  from `<dev/wscons/wsconsio.h>`; `Facts::vga_text`; rows can ask for VGA
  text (`ModeIs`).
- **check.sh** finds a compiler when `cc` is missing (gcc, clang,
  `/opt/gcc-*/bin/gcc`), and says so when there is none, rather than
  blaming the ioctl type.
- **spike.py:** every command over ssh runs under `sh -c` (csh); PENDIN is
  left out of the `stty -a` comparisons; a console with no TERM gets the
  type from `/etc/ttys`, said as SKIPPED with the reason; a spike that gave
  up before its first frame (plain mode) says so; on NetBSD Ctrl-Alt-F1
  before the screen's menu, on Haiku the Terminal made active first; on the
  screen, the other line styles, mono, the list in mono and each cap toggled
  (`x-*` PNGs), the panic's own frame, and SGR 30-37 on 40-47 at the shell
  (`x-colours`); DragonFly's first frame also in real-line seconds;
  `--loader` (illumos's VGA text) and `--nomodeset` (Linux's vgacon) for
  BIOS boots; the guest's files fetched without tar's `--exclude`, which
  illumos's tar lacks.

**Checked after the fold** (the same day, on czerny and the farm):

- czerny: `cargo test` 185 tests, the pty test 117 checks, `demo-test.py`
  and the header test (47 facts and 7 symbols) all pass, with no warning.
  No golden changed: czerny's pty is the ssh rule, which still cycles all
  three styles.
- Rebuilt through build-holt.sh with the header test, in each build guest:
  FreeBSD, NetBSD and DragonFly 47 facts (PENDIN added), OpenBSD 50
  (PENDIN, `WSDISPLAYIO_GTYPE` 0x40045740, ISAVGA 7 and PCIVGA 8, as
  ffi.rs has them), illumos 44 with no `HOLT_ABI_CC` (check.sh found gcc
  itself), Haiku 49.  All 7 symbols agree everywhere.
- spike.py, all consoles, BIOS and UEFI, on OpenBSD, NetBSD and DragonFly
  with the new binaries: no FAIL in any (346 checks ok on each).
  `--check-tty` and the `stty -a` comparisons pass on their ptys now.
  OpenBSD's screen says `OpenBSD's wscons on VGA text`, DEC, on BIOS and
  `on a framebuffer`, ASCII with clean `+-|` boxes, on UEFI: the display
  type is read right on both.  NetBSD's genfb, parked, shows no frozen
  cursor; DragonFly's syscons, parked with joined SGR and `2J`, prints
  nothing stray.  NetBSD's missing TERM is reported as SKIPPED with its
  reason, and the screen run is on `ttyE0` now.  DragonFly's runs needed no
  wrapper for csh.  Not re-run: FreeBSD, illumos, Linux and Haiku, whose
  spike behaviour the fold doesn't change beyond the rows checked by the
  unit tests (illumos's UTF-8 row was run in RT3 itself, as a private
  build; Haiku's locale rule only on ssh).

**What stays open.**

- **Open question 1, CP437:** only DragonFly's syscons would gain (illumos's
  tem and Linux's vgacon already map UTF-8 box glyphs to CP437 on VGA text,
  and FreeBSD's VGA text shows the same 9th-column gaps whatever is sent).
  Not tried.  Your call.
- **Open question 2, DragonFly's 9600 baud:** QEMU can't show it; computed,
  3.7 s a full frame and about 1.25 s a list scroll.  Raise the line to
  115200 (why the image chose 9600 is still *Check*), or plain mode by
  default there?  Your call.  (Answered: 115200, built 2026-12-09; open
  question 2.)
- **D13:** the locale arrives over ssh on illumos only.  `AcceptEnv LANG
  LC_*` for the BSD and Haiku images, as decided; Linux needs it too, and
  FreeBSD's login class may still set `C.UTF-8` over it (not tried).
- **Open question 6, the palette:** mono focus as reverse without bold
  would be crisp on every console seen (and on NetBSD's genfb in colour
  too).  Changing it moves every mono golden.  Your call.
- **NetBSD's image:** no TERM on the screen and the serial line (RT13's
  launcher or gettytab), and the `--test` image showing screen 1.
- **Haiku:** the resize criterion (0.5 s) is the Terminal's own delay, not
  bko-rescue's: accept 0.8 s, or keep it as a known limit.  A desktop
  notification taking the focus at boot would hit a real user too.
- **Not seen yet:** the OpenBSD rows on real hardware (rasops on inteldrm
  and the like is assumed to be efifb's), `ttyAMA0` on arm64, any real
  9600-baud line, and real VGA, which fills the 9th column that QEMU's
  screendump leaves blank.
- Small: the spike parks its cursor in a button's third cell and on the
  list's first row, not the selection (spike only; RT6's widgets park at
  the insertion point); escaping to illumos's loader prompt from COM1 once
  left the kernel console on ttya (seen once, not followed up).

## What RT11 found

Built 2026-11-25 on czerny (Rust 1.85.1), `src/app/`: Machine (`bko-holt
stick --json`), Type a location, the Network notice, Repository (the
password, the hint from the second wrong one, the recovery key through
`bko-holt recovery-words OUT --json`), the keyboard offer and the
Keyboard screen, Which machine?, Snapshot, the help screens these reach,
the bug report and its Advanced form, then a screen saying RT12 isn't
built.  Tested by `cargo test` (216 tests; the app's flows on the
scripted Ui and a fake system, 24 golden screens and 2 plain-mode
transcripts in `tests/screens/app-*`), `app-test.py` (the screens on a
pty with the fake bko-holt and a fake rustic-bko, both modes, 12 pty
goldens), `pty-test.py`, `demo-test.py`, the header test and
holt_schema.py over the scenarios.  No holt change.

- **The Ui grew** `words` (the recovery key's twelve fields: rows of
  three, the completion on its own line, Backspace in an empty field a
  word back, the words handed on as one `Secret`; in plain mode one line,
  read back numbered), `radio_live` (the Keyboard screen applies a
  layout as the focus moves; plain mode and the tests are `radio`), and
  `full_screen`.  Radio lists take rows that can't be chosen, each with
  why (`blocked`), a "Try it here" field (`try_it`); a text box can be a
  labelled short field (`To make it, type YES:  [     ]`) with a notice;
  a message can start its focus on any button (a fix is never the
  default).  A button row too wide for the box narrows its gaps (a help
  screen's six buttons drew over the border).
- **The runner** (`app::run`) catches SIGINT, SIGQUIT, SIGHUP and SIGTERM
  for the whole session, so the session's files are wiped before a signal
  ends it, in both modes: plain mode's password read (`tty::Quiet`) gave
  SIGHUP and SIGTERM back to their default when it ended, and a
  SIGTERM after the password left the password file (fixed:
  `tty::keep_signals_caught`).  The full screen's `Term` did the same
  when it dropped, so a hang-up during a job left the files (fixed the
  same way, 2026-12-22).  Full screen exits 128 + the signal; plain
  mode raises it again once the files are gone, as does a hang-up the
  full screen saw only as its end of input.  The shell (`s`) gets
  the terminal back, and isn't started when a signal is waiting; a SIGINT
  or SIGQUIT that came while it ran is dropped (a Ctrl-C or Ctrl-\ typed
  in it was the shell's).
- **Every program** runs with a small environment (PATH, `LC_ALL=C`,
  `BKO_HOLT_NO_COMMIT=1` in a dry run, and only the pty tests' fakes'
  `FAKE_BKO_*`), stdin from /dev/null or a pipe, a process group of its
  own, its output to 0600 files in the session's directory, read capped
  and wiped.  The session's directory is new, 0700, its base checked to
  be ours with no group or other bits (RT8's finding on `ram_dir`).
- **rustic-bko's answers** are read by `rustic-bko --repository URL
  --password-file F --no-progress cat config` (the ID, checked against
  the stick's `repository_id` by its first hex digits, at least 8) and
  `snapshots --json` (a list, or rustic's groups).  Its wrong password is
  rustic_core's error C002 ("No suitable key found"); the other codes are
  told by ssh's and the OS's words (`repo::MARKERS`).
- **Times:** `stick --json` gives each machine's `time` section:
  system.json's own once the backup tool writes it, until then the
  dump's in its layout (RT10l, built 2026-12-07).  A machine with
  neither (a layout dumped before RT10l) has the Machine screen say UTC
  (system.json's `written`), and Snapshot each backup's own offset
  (`02:00 UTC+01:00`), saying so.  With a section, the zone's TZif
  footer, else its `posix_rule`, is worked out here (`time::Rule`, no
  libc); the order is `time::ORDER`.  A Haiku machine's dump names the
  zone but carries no rule (Haiku has no zoneinfo), so a stick with no
  zoneinfo of its own (Haiku's) shows each backup's offset for it.
- **Space used off Linux:** the plan's `disks[].source.largest.used_bytes`
  and each `sizes[].used_bytes` have figures on the BSDs, illumos and
  Haiku, and for a pool on one partition (its `allocated`), once the
  layout was dumped by a bko-holt with RT10m (built 2026-12-07).  The
  screens read them as before, which there means not at all: only
  `data_wont_fit` and the shrink text show `used_bytes`, and off Linux
  (and for a pool) a smaller disk is `cant_resize`, whose row and text
  say only why (holt-json.md's open question 35), and a bigger one keeps
  its sizes.  Whether those rows show the space used is open question
  36 (answered 2026-12-09: yes; built the same day, rescue-screens.md's
  "Too small for the data").
- **The keyboard:** `keyboard.canonical` comes the same way (RT10l; a
  layout's section over 16 KiB is passed as null, the machine still
  choosable, since the review of RT10l); a
  machine whose backup has none gets no offer, and the password screen
  says the backup doesn't say.  The keyboard at start-up reads each
  passphrase's entries in `prompts` (holt-json.md's open question 34),
  else `boot_prompt.xkb`, the prompt's layout in XKB's names, first.
  The password's offer, its keyboard line and the Keyboard screen's
  "the machine's own" rows take `keyboard.at_setup` first (the layout
  `bko-backup setup` recorded the password was typed on, XKB names;
  bko-backup.md, BB7b), then `canonical`; `"ssh"` or null names none.  Linux
  changes the layout with `ckbcomp | loadkeys` (by a file in the
  session's directory); the other platforms' mapping table is open
  question 11 (`keyboard::NATIVE`, empty), so there, as on Haiku, the
  stick can't change it and says so.  Neither ckbcomp nor loadkeys is
  checked on the images (*Check* at RT13).
- **The bug report** is made in RAM (`/run/bko-rescue/reports/`, 0700)
  with the hint and the typed address in a `--strip-file`, then copied
  onto the BACKOTTER partition (`config.dev`), mounted read-write for that
  only, synced and unmounted; it stays in RAM when that fails, and always
  in a dry run (`report::DRY_RUN_TO_STICK`).  The mount commands per
  platform are *Check* (`report::mount_argv`).  No QR code (open question
  4): the text full width, as the mock does without half-blocks.
- **Defaults taken** where rescue-screens.md is open, each in one place:
  the BIP39 list is a copy of holt's (`src/bip39-english.txt`, a test
  compares them; holt-json.md's open question 9); the hint is system.json's
  `password_hint` as `stick --json` passes it (open question 2); the
  stick keeps the 5 newest reports (open question 9; holt-json.md's open
  question 17, "What bug reports on the stick changed" below); no step count in plain mode
  (open question 10); times as above (open question 6).
- **Not built here:** setting the
  network by hand (the button says to use the shell), DHCP from Try again
  (it waits 30 s for a route), the layout's "differs from the stick's
  copy" line on Snapshot (needs the backup's system.json, RT12),
  "this computer" off Linux (`here.dmi_uuid` is Linux's), and `--demo`
  starting from these screens.
- **Built since (2026-12-10, rescue-screens.md "A server seen for the
  first time"; approved 2026-12-09 by the user):** the sftp host-key screen
  and the login with a key file (keys only: no password form).
  `app/hostkey.rs`: ssh-keyscan and ssh-keygen (`-F`, `-l -E sha256`, `-y
  -P ""`), each bounded by a timeout; the key accepted appended to root's
  known_hosts in RAM and taken out at the session's end (`sys::end_session`,
  also for an earlier session a later bko-rescue wipes), the file's other
  bytes, mode and mtime as they were.  rustic-bko has no `sftp:` backend
  (`The backend type sftp is not supported`, checked on czerny with
  `0.12.0+backotter.7`): an sftp address goes as `--repository
  opendal:sftp` with `OPENDAL_ENDPOINT=ssh://HOST:PORT` (the port always:
  opendal's ssh takes the port after the last colon, so a bare IPv6 address
  works), `OPENDAL_ROOT=/PATH` (from `/`: opendal's root is always
  absolute, unlike restic's `sftp://`, whose path is from the login's
  home), `OPENDAL_USER`, `OPENDAL_KEY` (the session's copy of the key
  file) and `OPENDAL_KNOWN_HOSTS_STRATEGY=strict` (repo.rs, `sftp_env`;
  rustic's `process_config` reads `OPENDAL_*`).  A login name in an sftp
  address is letters, digits, `.`, `_` and `-` only, and a host may not
  start with `-`.  Tested with fakes (tests/sftp.rs; the pty runs put
  `fake-ssh/ssh-keyscan`, which finds no key, first on PATH).  *Check* on
  the images that ssh-keyscan and ssh-keygen are there.  **Built since
  (2026-12-14; approved 2026-12-10 by the user):** bko-holt's own batch,
  `--ssh-key FILE` and this same translation (keys only in v1, the
  server's key in root's known_hosts in RAM, the path always from `/`,
  the login name the address's else root, opendal's folder creation left
  as it is; holt/src/sftp.rs); bko-rescue passes the session's key copy
  as `--ssh-key` on luks-headers, snapshot-layout and every load with
  `--repo` (holt_args.rs, `App::ssh_key_for`), the copy wiped by
  `--wipe-secret` and redacted in bug reports; holt-json.md's open
  question 49.
- **Built since (2026-12-09, backup-store.md):** the scan of this computer's
  disks for backups.  `bko-store scan --json` (the stick's helper) runs once
  a session before Type a location; what it finds is listed in Type a
  location itself, a row per disk, the first chosen, above the field
  (rescue-screens.md's design; approved 2026-12-09 by the user, built
  2026-12-10: the first build's two screens, a row per machine, are
  gone).  A row's password is tried on each machine's repository on that
  disk; Which machine? lists those it opens, skipped when it opens one.
  No helper, or nothing found: the field alone, as before; a scan that
  failed or couldn't look everywhere is said there, with < Look again >
  (2026-12-22).  An old stick's folder is read read-only as
  bko-stick-restore reads it (backup-store.md's open question 2, approved
  2026-12-09 by the user, built 2026-12-10).  Linux only.  Its mounts
  (read-only, under /run/bko-store) are released by `bko-store release
  --keep REPO` when Disks is reached and at the session's end, but the
  chosen repository's (App::release_stores); the list is looked for again
  if Type a location comes back, its row chosen again (review of
  2026-12-09).  The two-stick box opens "This system can't be sure it is
  running from the stick ...", not "Another BackOtter stick is plugged
  in": two of bko-holt's reasons involve no second stick now.
- **Built since (2026-12-09, ro-boot.md "Two sticks"):** `bko-holt stick`'s
  two-stick guard on Linux.  Its `two_sticks` shows the Two BackOtter
  sticks box with bko-holt's reason (`strings::two_sticks_linux`), Retry
  and Shell; illumos keeps its own words.
- **Found in the mocks:** the Machine row "backed up from this computer"
  doesn't fit 66 columns with the date, so that row drops the date (the
  first line has it); XKB's UK layout is `gb`, not `uk`; `candle`, on the
  recovery key mock, isn't a BIP39 word; plain mode's transcript gives
  the recovery key `r`, which is Report everywhere else (it is `u`
  here); the Network mock's "cable in, but no address after 30 s" can't
  be said before Try again has waited.
- **The review's fixes** (2026-11-25): the ID check fails closed (a
  stick ID that is too short or not hex, or a `cat config` with no
  readable `id`, is the `repo_id_mismatch` screen saying it couldn't
  check: `repo::id_check`); the dry run's `DRY RUN: nothing will be
  written` is on every screen now, not only from RT12 (the app's
  `Banner` puts it in each dialog's title line, and before each title in
  plain mode); a machine whose address `repo::place` can't take is a
  blocked row with its reason; a job's kill is its whole process group
  (`ffi::kill_group`, `kill` in the header test); Try again looks for
  bko-holt and rustic-bko again; a report whose strip file can't be
  written isn't made; plain mode's password prompt offers the other
  choices as its transcript does, and the kept password is `p` there; a
  variant the stick hasn't offers its base layout (the line's wording is
  `strings::offer_base`, a default: the mock's names dead keys only).
  Snapshot still filters by hostname alone: no backup carries an install
  ID tag to filter by (rescue-screens.md's "and its install ID tag" needs
  the backup tool to write one first).

## What RT12 part 1 found

Built 2026-11-25 on czerny (Rust 1.85.1), `src/app/`: Disks (the
overview, the list per old disk, the offer for a disk up to 10 % smaller
or bigger, the decision for a bigger shrink whose data fits, the refusal
with the figures, keep-or-grow for a much bigger disk), Passphrases (and
the keyboard at start-up), the Resume offer, Review (the fullest case's
Changes, the typed serial confirmation, Commands, Advanced: another
filesystem), then a screen saying the Restore itself (RT12's second
part) isn't built.  `plan.rs` reads the plan and status documents (fail
closed), `disks.rs` and `review.rs` are the screens, `layout.rs` the
layout's copy, `holt_args.rs` gained `--fit-largest`, `--reformat`,
`--removable --no-nvram`, `--through plan` and `Load::run_of` (Restore's
run is Review's argument list with `--through close --commit
--expect-plan`).  The Ui grew `passphrase` (fields, Enter to the next),
`review` (rows with a field each, Restore checked against them, the
typed values kept across Commands and Back) and `cycle` (Space cycles a
row's choices, the focused row's note under the list); lists take items
of several rows; menus pick on Enter; plain mode flows numbered choices
among the lettered ones, and an empty line can take the chosen row.  No
holt change.  Tested by `cargo test` (243 tests: the flows on the
scripted Ui, 16 new golden screens and 2 plain-mode transcripts, the dry run's
every bko-holt command without `--commit` and under
`BKO_HOLT_NO_COMMIT=1`), `app-test.py` (Disks to Review on a pty, full
screen and dry run, the fake's key-file checks, 4 new pty goldens), `pty-test.py`,
`demo-test.py`, the header test and holt_schema.py over every scenario.
Fixtures: `testvm/rescue/make-disk-fixtures.py` writes
`scenarios/app-rec-debian13` (debian13-stack's recorded plan and its
status after partition, answering every call) and the hand-written
`app-lovelace`, `-dry` and `-small` (the mocks' disks, by fit's rules;
no guest has them); `fake-bin/mount` was the config partition's
read-only mount for the pty runs (since "What stick --copy changed", a
mount that refuses every mount).

- **Defaults taken** where rescue-screens.md and holt-json.md are open,
  each in one place:
  - The layout's copy (holt-json.md open question 8, which blocks RT12;
    replaced 2026-11-26, "What stick --copy changed"):
    the stick's system.json, copied off the config partition mounted
    read-only (`layout::FROM`, `mount_ro_argv`), its checksum not checked
    again (bko-holt checked it at `stick --json`; no SHA-256 here, D2).
    A typed location has no layout: a screen says so.  A real stick's
    system.json isn't a layout load takes until the backup tool's spec
    says how it carries the dump: bko-holt then refuses it
    (`layout_refused`), and Disks shows that as its problem (gone with
    "What stick --copy changed": a system.json carries it as `layout`).
  - The size line (J5): `plan::OFFER_PCT`, 10.  Each disk agreed gets its
    own `--fit SRC=PCT` (since RT10n, 2026-12-07; before it one
    `--fit-largest`, the largest percentage, applied to every disk);
    Review's "as you chose" marks a decided shrink.  The much bigger
    screen keeps the old sizes at first and offers "Grow / to N, to fill
    the disk" where `sizes[].grow` says it can (`--fit SRC=fill`, run as
    a second plan only when chosen); Review says "/ grows from X to Y, to
    fill the disk, as you chose" (open question 16: shown every time, as
    drawn).  Since RT10n's review fixes: where `grow.mount_stays` says
    what is mounted keeps its size, each line names the partition and
    says the mount stays; an MBR's reach (`grow.unused_bytes`) is never
    "to fill the disk"; a shrink past 99 % (`fill`) is decided like any
    other and passes `--fit SRC=fill`; and a bko-holt whose api lacks
    `fit_per_disk` gets no size change at all (`App::fit_per_disk`).
  - A disk a little bigger: the offer has < Keep the old sizes > beside
    < Grow the system partition >, the focus on Keep (the mock's offer
    worded for growing had no way to take the disk as it is), and no <
    Another disk > (four buttons don't fit the box; Esc and Back are the
    disk list).
  - A disk with no serial of its own (none, one another disk shares
    (`serial_shared`), one of spaces, or one longer than the screens show
    whole) is confirmed by typing its size and kernel name, `12.9 GB vdb`,
    as its row shows them (`review::confirm_by`); case and spaces aside.
    The model can't tell two alike apart (two of one size and model, a
    USB bridge's one serial for every disk) and may be too long to type;
    the name is this boot's and unique.  Review's text says so when any
    row asks for it.
  - Review's rows are every target the run writes: `will_erase` says
    ERASED, a target with `writes` but no wipe says WRITTEN, a resume
    says "goes on".  A problem the plan still has opens its help screen
    when Restore is pressed (a text line can't take the focus).
  - The keyboard at start-up: `keyboard::boot_prompt` reads RT10l's
    `boot_prompt`: its `xkb` when given, else US for `us_fallback`, the
    loader and OpenBSD's boot, else the console's layout where `native`
    is named; where none of these is given (`where` `none`, a builder
    bko-holt doesn't know, two prompts in different layouts, a dump
    before RT10l), or an older dump has US from Debian's initramfs.conf
    alone (`guessed_us`, QA 29), the Passphrases line says it isn't
    known.  `where`
    `system` (a container the running system opens after switch-root,
    since the review of RT10l) gives the console's map in its `xkb`.  Its screen has a <
    Back > so Esc is Back, as the mock's text says.  Since open question
    34 (below, "What open question 34 built") it is offered before each
    passphrase, from that passphrase's entries in `prompts`.
  - Resume (J14 interim): `status --json` with the map after Disks (a
    resume's passphrase is asked once) and again with the keys; shown
    when this session's records show work (`recorded`, `partitioned`,
    `restore_started`); Go on only with `resume.go_on`, and preselected
    only when `marks.snapshot` is the chosen backup or it makes the file
    systems anew.  Go on's run is
    `--only` status's `next`, no `--erase`; RT12's second part runs the
    rest stage by stage.
- **Found, not fixed (for holt):** `load --only plan --json` reports
  every target's `will_erase` false and leaves `partition` out of
  `writes` (`target::partition_runs` returns false for any `--only`
  other than partition), so the recorded rec-* plans (made with `--only
  plan`) show no target as erased.  bko-rescue plans with `--through
  plan`, which computes them; the fix in holt (`opts.only.filter(writes)`)
  would touch text mode's `--only plan` notes, so it is left for a
  holt change of its own.  (Since 2026-12-28 `--only plan` does report the
  `only_copy` problems of the run that it plans, and fails by them.)
- **Found in the mocks:** sizes of three figures are `32.0 GB` and `20.0
  GB`, not `32 GB` and `20 GB`; the decision's plain transcript asks
  `[1, 2, o, b]` where every list asks `[1-2, ...]`; the overview's "has
  data" and Review's "Not touched" order follow the plan's candidates.
- **Review fixes (2026-11-25, `rescue: review fixes for RT12a`):**
  - A serial is never cut: a Review row (and a disk list's) whose serial
    doesn't fit beside the field goes on a line of its own; Review's
    fields take rows of several lines (`widgets::serials::room`).
  - Start again is J14's: Review plans `--only partition` (RT12's second
    part found that is a run's events under `--json`, not a plan, and
    plans `--through plan`: "What RT12 part 2 found") with every
    target in `--erase` (with this session's record `--through` skips
    partition, so the rows said WRITTEN and, once the copy began, the plan
    had `remake_after_restore` with no way on), and Review's runs
    (`App::reviewed`, a list now) are `--only close` when status's `open`
    says anything is open (or doesn't say), `--only partition`, `--through
    close`, each with `--erase`, `--commit` and the plan's hash.  Its
    plan's `ours_busy` (what that close lets go of, in bko-holt's own
    words) doesn't block it.  The containers are made anew, so their
    passphrases are asked again, twice (`App::pass_round`); Go on after
    that asks the first time's again.
  - Back inside Disks (the start-up keyboard offer, a key it can't ask,
    a failed plan or status) is the overview, not Snapshot; Review's "Go
    back and change it" is Disks (`Go::BackTo`), a key's problem the
    passphrases, `remake_after_restore` and `other_snapshot` the Resume
    choice.
  - Review blocks (and says why) a target the plan writes that isn't
    among its candidates, and a plan with nothing to confirm.
  - No Advanced once a shrink or grow is agreed (bko-holt refuses
    `--reformat` with `--fit`; a fit agreed later drops the
    choice), nor on Go on.  So the mock's fullest Review (a shrink and
    XFS) can't happen: its golden has the shrink without XFS.
  - status's `next` must be a stage of `plan::STAGES`; status is read
    with `STATUS_MAX` (64 KiB).
  - The mocks' words: the decision's "the system partition (/)", the
    passphrase's disks and roles, the start-up keyboard's own layout and
    German's Y and Z (`strings::layout_moves`), Raw output on the much
    bigger disk, the mocks' key lines, no blank line above Review's list.
- **Not built here:** Restore, Done and Failure (RT12's second part), so
  the dry run's walk through the commands too; the layout from the
  backup itself (needs the backup tool); the Snapshot line "this
  backup's disk layout differs"; Resume after a reboot (RT10o's `open`); Failure's install without an
  entry (`--removable --no-nvram` is in holt_args.rs, unused).

## What RT12 part 2 found

Built 2026-11-25 on czerny (Rust 1.85.1), `src/app/restore.rs`: the
Restore (Review's runs started on their own, their events followed by
demo.rs's `Follow`, Cancel? and Stop), Done, Failure with each stage's
help, Try again and Install without an entry, the restore log on the
stick, the dry run's walk through every command, and a restore an earlier
bko-rescue started, followed again.  sys.rs gained `Running` (a load
started: `How::Child` for a dry run, a direct child in a session of its
own; `How::Detached` for a restore, `systemd-run` with holt-json.md's
properties where systemd runs and we are root, else `setsid`), the FFI
`setsid` (in the header test: 9 symbols) and `signal_pid` (one pid, never a
group).  The Ui grew a progress dialog's text under the gauge and keys
with no button (`l`), and a message whose Esc is Back with no Back drawn.
No holt change.  Tested by `cargo test` (271 tests: the Restore to Done
and its log on the stick, Restart with the stick in, the dry run's 92
`would` commands, a dry run that commits stopped at once, a failed boot's
help, raw output and Try again, Install without an entry, Cancel then
Stop to the lock's pid, a lock naming another process never signalled,
the files kept while a detached load runs, a dry run's child in a
session of its own, systemd-run's arguments; 6 new goldens and a plain
transcript), `app-test.py` (17 tests, 5 new on the fake: Done, the dry
run, a failure with its help and Try again, a stop, plain mode; 5 new pty
goldens), `pty-test.py`, `demo-test.py`, the header test and holt_schema.py
over every scenario (403 files).  Then one real end-to-end check:
`testvm/rescue/real-dry-run.py` in debian13-stack's HoltTest rescuer on
chopin (`ht1-debug.sh` setup, bko-holt built from main, the rescuer kept
up), the whole flow in plain mode against the real bko-holt and
rustic-bko: 92 commands would have run (boot's 22 and close's 10 among
them, J11), exit 0, and the targets, the decoy and the stick's image
whole-disk md5 the same before and after, no partition record or lock.

- **Fixtures:** `make-disk-fixtures.py` builds `app-rec-restore`,
  `-dry`, `-notdry`, `-fail` and `-stop` from rec-debian13-stack's
  recorded documents and streams: RT12's flow (one `--through close
  --commit` run) isn't recorded, so its stream is the staged run's under
  one `start` and `end`; the failure (grub-install in boot) and the stop
  (stopping, the archiver's 130, `end` 5: `stopped.events`) are built.
  fake-bko-holt makes `start`'s pid its own, ends a stream on SIGTERM as
  bko-holt's stop does, and with `FAKE_BKO_HOLT_RUN_DIR` holds a lock there
  and says so in the api's `run_dir`.
- **Defaults taken** where rescue-screens.md is open, each in one place
  (`restore.rs`'s consts, `strings.rs`):
  - The restore log is bko-holt's own (`start.log`), gzipped (`gzip -n
    -9`, a halved tail until it is under `LOG_GZ_MAX`, 2 MiB; kept as
    `.log` where there is no gzip), in RAM (`/run/bko-rescue/restore-logs/`)
    and in the machine's `restore-logs/` on the config partition, the
    newest `LOGS_KEPT` (10) kept (more under a wrong clock: holt-json.md's
    open question 26).  Not copied to the repository:
    bko-rescue only ever reads it (stick-config.md says both).  A dry run
    saves none; a typed location (no machine folder) keeps it in RAM.
  - A dry run's Done offers Show the commands, Leave and Shell, never
    Restart or Power off (`DRY_RUN_RESTARTS`): `sudo bko-rescue --dry-run`
    runs on installed systems.  Its Failure's last button is Leave.
  - Power off on Failure asks first (the RAM's state, temporary keys
    among it, goes with the power); Done's doesn't.  Restart asks first
    only when the stick's partition is still there.
  - Cancel?'s words don't promise a resume after a restart: within the
    session Try again goes on; after one, J14's interim offers only Start
    again.
  - The assemble stage's label is from what it runs: encryption, RAID and
    volumes, or "Set up RAID and encryption" for both.  Time left is the
    copy's rate over the last minute; no file count (J17).
  - Try again (and Go on, which RT12a ran as one stage): `status --json`,
    then each stage from `next` to `close`, `--only STAGE --commit`, under
    a new plan's hash (OpenBSD's changes after partition), `--erase` only
    when partition runs again.  Install without an entry plans with
    `--removable --no-nvram` and runs boot and close alone.
  - Stop: the lock's pid must be `start`'s, and on Linux its start time
    /proc's; off Linux the start time isn't compared (holt-json.md's BSD
    `ps -o lstart` and illumos `psinfo` aren't read here).  A dry run's
    child (no lock) by its own pid.
  - `systemd-run` gets 60 s.  When it gives no answer by then, or fails,
    systemd may have started the unit all the same: `systemctl show` is
    asked for its state, for 30 s at most (2026-12-23).  A unit that runs
    is followed as after an ordinary start, and so is a load that ended
    meanwhile, when its events file isn't empty.  One that isn't there,
    or failed, is "bko-holt couldn't be started".  With no answer, or the
    unit's start still queued, the restore may be running: its files and
    `run.json` stay, and the screen says so (rescue-screens.md, 10b).
    Before, it was "couldn't be started" each time, and leaving
    bko-rescue wiped a running restore's files.
  - While a detached load runs the session's files are kept for it, and
    `run.json` beside the sessions names them, its unit (all written
    before load is started, or systemd is asked to start it) and its pid,
    at once where the system says it (our child's, or the unit's
    `ExecMainPID`), else when its `start` does; a bko-rescue
    started again follows it ("A restore is still running", Follow it),
    with no Try again (its arguments were the other session's), and wipes
    them once it ends, or at once when its pid is gone.  While no pid is
    known it asks systemd about the unit, as above: one that runs is
    followed, one that isn't there or failed is gone, and in doubt nothing
    is wiped and no other restore can be started (rescue-screens.md, 10b).
    With no unit either (no systemd, or an older bko-rescue's `run.json`)
    and no `end`, nothing is wiped: "A restore may still be running" (Look
    again, Go on, Shell).  When the events file can't be opened after Follow
    it, a screen says so, and why, and whether the restore goes on or is
    only open in the other bko-rescue (Look again, Shell, Leave
    bko-rescue).  Since 2026-12-23
    `run.json` also says how many runs come after this one (`steps_left`)
    and what those before it did (`done`, `skipped`): the runs to come are
    in the other bko-rescue's memory alone, so a followed run ends in Done
    only when it was the last (rescue-screens.md, "10d. A followed step's
    end").  Before, a followed `--only partition` ended in Done, with
    Restart.  And it names the bko-rescue that wrote it (`owner`, its pid
    and start time): while that one is open its files are never wiped
    here, as its next run reads them, and it is only looked on
    (rescue-screens.md, "10e. A restore another bko-rescue still runs").
    Before, following one step of a Go on took the password, the key files
    and the layout away from the next.  They are left alone too when
    `run.json` names another run by then, and it is read again after Follow
    it.  Another session's `run.json` is put back when the restore that
    replaced it ends: its load may be the one running, and bko-holt refused
    ours (`lock_held`).
- **Found, fixed:** Start again's Review planned `--only partition`,
  which under `--json` is that stage's run (events), not a plan document:
  against the real bko-holt Review would fail.  It plans `--through plan`
  now and shows every target ERASED (its runs wipe them all); the
  fixtures' `--only partition` plan, a call no bko-holt answers, is gone.
- **Found in the mocks and specs:** Done's `systemd-cryptenroll ...
  /dev/nvme0n1p3` needs the restored device, but `tokens` names only the
  container and kind, so the line says DEVICE and how to find it; the
  help screen's four buttons and "Esc: back" leave no room for < Back >
  (Esc is Back there, with < Back > in plain mode only); Restore's figures
  have a file count no event gives; plain mode's key line for Restore comes
  once, before the stages, not after; and a HoltTest backup's hostname is
  the farm host's (chopin), so the Machine screen named it so in the real
  run.  The stick itself still can't be real end to end: its system.json
  isn't a layout load takes (holt-json.md open question 8), so
  real-dry-run.py answers `stick --json` alone with a document naming a
  FAT image on a loop device that holds the dump (real since "What stick
  --copy changed").
- **Not built here:** `rustic-bko` restores to the repository (the log's
  copy there); the per-platform restart, power off and mount commands are
  *Check* at RT13 (`restart_argv`, `power_off_argv`); a full-screen pass of
  the real dry run (plain mode only); the systemd-run path is unit-tested
  for its arguments and, with fakes of systemd-run and systemctl, for a
  start without an answer, never run (the pty tests aren't root, and a dry
  run is a direct child).

**RT12 part 2's review (2026-11-25).**  Re-run on czerny and, end to end,
on cinqcent (`real-dry-run.py` in debian13-stack's rescuer, bko-holt
54fa2fbf from main: 92 commands would have run, boot's 22 and close's 10
among them, exit 0, vdb, vdc, the decoy vdd and the stick image whole-disk
md5 the same before and after, no partition record, no lock, no session
left in `/run/bko-rescue`).  Fixed:

- **Try again and Install without an entry wrote what wasn't confirmed.**
  Each re-plans and runs under the new plan's hash, which never compared
  the new plan's targets with the disks whose serials were typed: a disk
  put in at a confirmed one's name (likely off Linux, where `--map` names
  a node) would have been erased unconfirmed.  Review now keeps the disks
  it confirmed (`App::confirmed`) and whether it erased them; the new plan
  must write only those, each the same size, model, link and serial
  (`restore.rs`, `same_disks`), else "the disks changed", whose fix is
  Disks (the confirmations asked again), never a run.  On OpenBSD and
  NetBSD the serial is the disklabel's DUID, which partition writes
  (holt-json.md, "What RT10j found"): once partition is done there, it may
  differ.  Try again's `--erase` is only for a Review that erased (never
  Go on's).  Tests: the unit rules, and `app-rec-moved` (a 16.1 GB disk at
  vdb after the boot stage failed) for both.
- **The stage rows of a resume.**  Go on's Restore had the stages before
  status's `next` unticked to Done; they are now as status says (done, or
  `[-]`, never ticked otherwise), as Try again's are.  Start again's `--only
  close` first no longer ticks Finish (its rows aren't merged when more
  runs follow), and a later run's skip of a stage done earlier in the same
  restore doesn't untick it.  Test: `app-rec-goon`, Go on's six runs to
  Done.
- **Principle 6:** `end` 0 with another exit status after a stop was asked
  counted as through; it is Failure now (the first arm covers a stop that
  came too late).
- **A long run's tail:** an earlier bko-rescue's run is found running or
  ended from its events' last 4 MiB, the line it begins in left out, by
  its `start` and `end` alone (Follow's order checks failed there).
- **Smaller:** the boot loader's help goes by the plan's `here.boot_mode`
  (a UEFI start with read-only variables has words of its own,
  `BOOT_WHY_READ_ONLY`); "stopped" says the copy was interrupted only when
  it was; Try again with no `next` says so; its all-done Done keeps the
  restore's time and log; dry Done no longer promises a log; Failure's
  error lines keep their indent when wrapped; the Restore's "Now:" line is
  the mock's, without the command's place (`Follow::doing`); the harness's
  race (an earlier prompt taken for Done's) is anchored; a comment on a dry
  run's child's group corrected.  The Restore screen has a golden
  (`app-restore.txt`).
- **Left as they are:** the gauge's bar width, its timer, `38.2 GB of 61.2
  GB` and the padded `<  Cancel  >` are the widgets' own (w-progress.txt),
  not the Restore's; an attached run's Done asks nothing about the stick
  (its device isn't known without reading it, and asking on every
  stick-less restore would be wrong).

## What stick --copy changed

2026-11-26, after the user approved holt-json.md's open question 8 with its
recommendation: the layout's copy is `bko-holt stick --copy INSTALL_ID OUT
--json` (holt-json.md, "bko-holt-stick-copy" and "What stick --copy
found"), OUT the session's `layout.json` in its 0700 directory.  bko-holt
checks system.json's `.sha256` and writes the dump it carries (its
`layout`) from the bytes it checked; bko-rescue mounts nothing for it and
reads no FAT.  `layout.rs` lost `FROM`, `mount_ro_argv` and the read-only
mount; the restore log's read-write mount is as it was.  Its run is
`holt_args.rs`'s `HoltCmd::StickCopy`; the document must be
`bko-holt-stick-copy` of the api's version, exit 0, for the machine asked
for, with `bytes` the file's size, else the file is wiped and Disks shows
bko-holt's words (`strings::layout_refused`).  The `layout_refused`
interim is gone: a system.json with a layout now passes, and one without
(every one today: the backup tool isn't built) is bko-holt's `no_layout`.

- **Fixtures:** `record-stick.py` records `stick-layouts` (lovelace's
  system.json carrying holt/tests/corpus/debian13-stack's dump; its
  `03-copy` wrote that dump to OUT byte for byte) and stick-three's
  `08-copy` (`no_layout`).  `make-disk-fixtures.py` puts `03-copy` in each
  app-lovelace and app-rec scenario in place of `system.json` and
  `system.path`; app-three and app-dry get stick-three's `08-copy`.  The
  fake writes a `stick --copy`'s `out` to its argv[3] and doesn't watch it
  as a key file (the session keeps it); the Rust tests' fake answers it
  from the disks scenario, then the stick's.  `fake-bin/mount` refuses
  every mount.
- **Tested** on czerny (Rust 1.85.1): `cargo build` without warnings,
  `cargo test` (281 tests: the copy's argv, the layout the fake wrote used
  by every load, no mount; a refusal said in bko-holt's words, no load
  run), `abi/check.sh`, `pty-test.py`, `demo-test.py`, `app-test.py` (the
  copy once, its OUT every load's layout; the refusal's words) and
  holt_schema.py over every scenario.  No golden changed.
- **Real end to end** (chopin, debian13-stack's HoltTest rescuer kept up by
  `ht1-debug.sh`, bko-holt built from this tree, HT_PORT 2694):
  `real-dry-run.py --stick-dir` now makes a real stick, a GPT image on a
  loop device, marker.py's config partition as partition 3 with the
  machine's system.json (the share's layout as its `layout`) and the
  marker on partition 1 mounted at /cdrom.  No wrapper: `stick --json`
  found it (`/dev/loop4p3`), `stick --copy` wrote the share's layout byte
  for byte (57009 bytes), the plain-mode dry run would have run 92
  commands and exited 0, and vdb, vdc, the decoy vdd and the stick image
  kept their md5; no partition record, no lock, no session left.  Then
  `ht1-debug done`.
- **Review fixes** (2026-11-26): the api document must list
  `stick_copy` (`NEEDS`), so an older bko-holt is "too old" at the start,
  not an unknown `--copy` on Disks.  A refusal names bko-holt once: its
  "bko-holt stick --copy:" prefix is taken off before
  `strings::layout_refused`.  A Rust test covers `LAYOUT_NOT_WRITTEN`
  (another size, another machine, exit 1 with a copy document: the file
  wiped, no load run).  `HOLT_MS` covers `stick --copy` too, and says
  what each reads.  `real-dry-run.py` unmounts /cdrom and frees its loop
  device on every path out, only while the loop device is still its
  image's.  app-three's and app-dry's report calls are `09-report` and
  `10-report-unredacted`, after stick-three's `08-copy`.  Not changed,
  with why: the document's `out` isn't compared with the path asked for
  (the file at that path was wiped before the run, so what is there now
  is this run's); the copy runs without a gauge (it now reads one
  machine's system.json, at most 64 MiB, within `HOLT_MS`).
- **The marker's dump_schemas** (2026-11-26, holt-json.md's open question
  11): nothing in bko-rescue changed.  The backup tool now has a check to
  warn at write time when a stick can't read a machine's dump schema; a
  stick that still gets one shows `layout_refused` on Disks, as before.
  `stick --json`'s `image.dump_schemas` and the api document's
  `dump_schemas` are new members bko-rescue doesn't read; holt_schema.py
  takes both.

## What the LUKS headers' fetch changed

2026-11-26, holt-json.md's open question 12 (approved that day with its
recommendation): a layout that kept LUKS2 headers (`dump
--keep-luks-header`, an Ubuntu Core's encryption always) has them in the
backup, and bko-rescue fetches them before the first plan.

- `stick --copy`'s document now has `luks_headers`, the count; `layout.rs`
  keeps it (`App::layout_headers`; none from an older bko-holt, which
  refused such a layout).
- On Disks, after the layout and before the first plan, `header_dir` runs
  `bko-holt luks-headers LAYOUT DIR --repo URL --password-file FILE
  --snapshot ID --json` (`HoltCmd::LuksHeaders`) under a gauge
  ("Fetching the encryption headers", `HEADERS_MS` 600 s): DIR is `h` in
  the session's directory.  bko-holt makes it 0700, each header 0600, each
  checked against the dump's size and SHA-256.  The document must be
  `bko-holt-luks-headers` of the api's version, exit 0, DIR as asked, and
  one plain file of its row's size in DIR for each header the copy
  counted; else DIR is wiped and a problem screen says bko-holt's words
  (`headers_failed`: Try again, Back, Report; its help says to choose the
  newest backup when a header isn't the dump's).
- Every load from then on gets `--luks-header-dir DIR` (`Load`'s
  `luks_header_dir`, set in `full_load` only for the snapshot the headers
  came from), so Review's plan and Restore's run name it alike.
- Another snapshot or machine (`forget_disks`) wipes DIR; the next Disks
  fetches again, and so does a fetch cancelled or timed out on its gauge
  (bko-holt is killed before its own undo; review fix).  The session's
  wipe (`sys::wipe_dir`) goes into `h/` only, on the session's own file
  system, each file zeroed, a link removed and never followed.  Any other
  directory is only removed when empty: a mount point left at `mnt` (the
  stick's config partition, its umount failed) keeps every file (review
  fix; before it, the wipe went into every directory).
- A dry run fetches them too: it reads the repository only, and
  `BKO_HOLT_NO_COMMIT` allows it.
- **Fixtures:** `record-luks.py` records `luks-headers` from a real
  bko-holt and rustic-bko (two small test LUKS2 containers, two backups:
  the fetch, a mismatch, a wrong password).  `make-disk-fixtures.py`'s
  `app-lovelace-luks` is app-lovelace with its layout keeping the two
  headers that recorded fetch returns (its copy counting 2, its bytes and
  SHA-256 the changed layout's), that fetch, and `--luks-header-dir *` in
  every load.  fake-bko-holt
  makes DIR and its headers (test bytes of each row's size) for a
  `luks-headers` call and watches them as key files; the Rust tests' fake
  writes them itself and matches loads without `--luks-header-dir`.
- **Tested** on czerny (Rust 1.85.1): `cargo build` without warnings,
  `cargo test --locked --offline` (300 tests: the fetch's argv and its
  place before the first plan, every load's `--luks-header-dir`, another
  snapshot fetching again, a refusal and a document that isn't as it says
  (nothing planned, nothing left), a layout that kept none fetching
  nothing, the session's wipe into `h/`), `abi/check.sh` (49 facts, 9
  symbols), `pty-test.py` (117 checks), `demo-test.py` (0 failed),
  `app-test.py` (311 checks, 0 failed, `test_disks_kept_headers` among
  them) and holt_schema.py over the scenarios, holt's goldens and corpus
  (508 checked, 0 problems).  No screen golden changed.
- **Review fixes tested** on czerny (Rust 1.85.1): `cargo build` without
  warnings, `cargo test --locked --offline` (301 tests, the cancelled
  fetch and the wipe leaving `mnt` among them), `abi/check.sh` (49 facts,
  9 symbols), `pty-test.py` (117 ok), `demo-test.py` (383 ok),
  `app-test.py` (311 ok, 0 failed) and holt_schema.py (508 checked, 0
  problems).
- **Not done:** no image was rebuilt; the next image round's bko-holt and
  bko-rescue must both be from this commit or later for a kept-header
  layout to restore from the stick.  When bko-rescue goes on the images
  (RT9), its rescue-bin and the images' holt-bin must be refreshed
  together; marker.py already refuses a bko-holt without `luks_headers`.  No real stick has restored a
  kept-header machine end to end yet (no HoltTest path runs bko-rescue).

## What room on the partition changed

2026-11-26, holt-json.md's open question 13 (approved that day with its
recommendation): every image's config partition is 256 MiB, and the
backup tool checks the room before it writes (`stick.rs`'s `room_check`,
stick-config.md's "Room on the partition").

- Nothing in bko-rescue changed.  `room_check` keeps room for its
  restore logs: `LOGS_KEPT` (10) of `LOG_GZ_MAX` (2 MiB), plus the one it
  writes before it removes the oldest.  test_marker.py checks that
  bko-holt's copies of the two equal `restore.rs`'s, so a change to either
  must change both.
- On a stick from an older image (32 MiB on the BSDs, illumos and Haiku),
  a save can still fail for room: the log stays in RAM and the end screen
  says why, as before.
- Where there is no gzip, the log is kept as `.log`, not capped at
  `LOG_GZ_MAX` (up to `LOG_READ_MAX`, 32 MiB), so `room_check`'s room is
  short for it.  Every image has gzip; left as it is.
- Bug reports saved to the stick (`backotter/reports`, with their
  `-UNREDACTED` twins) took room the logs need, and `room_check` can't
  see reports saved after the backup.  holt-json.md's open question 17
  (approved and built 2026-11-26): bko-rescue keeps the 5 newest and
  never lets a save leave under 22 MiB ("What bug reports on the stick
  changed" below).

## What a stick without the layout says

2026-11-26, holt-json.md's open question 16 (approved that day with its
recommendation): when the stick has no room for a machine's whole
system.json, the backup tool writes one without its layout, with
`layout_left_out` saying why (stick-config.md, "Room on the partition").
The stick still finds the backup; it can't restore the disks.

- `layout.rs`'s `layout_file` returns `NoLayout`: the words, and whether
  bko-holt's refusal was `no_layout`.  The Disks screen's problem then
  has its own why (`NO_LAYOUT_ON_STICK_WHY`: each backup records the
  layout, this stick holds no copy, this bko-rescue can't take it from
  the backup yet) and what to do (`NO_LAYOUT_ON_STICK_TODO`: another stick
  that holds it; and, if bko-holt's words say the stick had no room, make
  room or write a newer image and back up again, while the machine still
  runs).  bko-holt's own line says why the layout was left out.  The
  room advice is conditional because bko-rescue sees only the code:
  `no_layout` also covers `system_too_big`, which no stick takes, and a
  system.json with no `layout` at all (open question 18 gives the reason
  as data since: "What the stick's reason for no layout changed").  A typed address and every other refusal keep
  `NO_LAYOUT_WHY` and `NO_LAYOUT_TODO`.
- The title is as it was, so app-plain's golden didn't change.
- Not done then: the first screen didn't say it (`stick --json` had no
  field for it; built since, open question 18); the fetch from the backup is open question 15's (built since:
  "What a snapshot's own layout changed").

## What bug reports on the stick changed

2026-11-26, holt-json.md's open question 17 (approved that day with its
recommendation): bko-rescue keeps the newest reports on the stick and
leaves the restore logs their room.

- `report.rs`'s save, with the partition mounted: statvfs on the mount
  point (`Sys::room`, `ffi::free_room`) gives the room and the cluster;
  `backotter/reports` is listed; `reports_to_remove` names the pairs
  beyond the newest `REPORTS_KEPT` (5), a pair being
  `bko-report-STAMP.txt` and `bko-report-STAMP-UNREDACTED.txt`, newest by
  STAMP, the one just written always kept; `report_room` refuses a file
  over `REPORT_MAX` (64 MiB), one that doesn't fit, and one whose save
  would leave under `REPORT_ROOM_MIN` (22 MiB: `LOG_GZ_MAX` x
  (`LOGS_KEPT` + 1)), the removed pairs counted as freed.  Then the copy,
  the removal, and a sync of the folder.  Restore logs are saved as
  before.
- A refusal keeps the report in RAM, and "Report saved" says why and to
  copy the other reports in `backotter/reports` off the stick on another
  computer, or, when there are none, files not needed ("the older
  reports" until open question 20 changed it).  When both
  reports were made and one couldn't be saved, the screen now says why
  too; both reasons when both failed for different ones.  A folder that
  can't be listed doesn't stop the save: it goes ahead unchecked, and
  nothing is removed.  When older reports went, it says how many
  ("The stick keeps its 5 newest reports, so the 2 oldest were removed").
- Since open question 20 (2026-12-07, 17df585b): a save whose stamp isn't later
  than every other pair's removes nothing, and "Report saved" says a
  clock looks wrong, with the latest stamp, so the older reports stayed.
  The 22 MiB floor still holds; its refusal says to copy "the other
  reports" off.  A pair from the future stops the removal until it is
  copied off.  Golden `app-report-saved-clock`.
- Since open question 26 (2026-12-07): restore logs keep the same rule.
  `restore::logs_to_remove` names the logs beyond the newest
  `LOGS_KEPT`, unless another log's stamp isn't earlier than the new
  one's: then none go, and the latest stamp comes back (`LogAt::Stick`'s
  `clock`).  The log just written is never removed.  Done and Failure
  then say a clock looks wrong, with both stamps, in place of the path;
  in short, or not at all, when the box has no room for them (`fit_log`,
  review fixes 67bf0283).  Goldens `app-failure-log-clock` and
  `app-done-log-clock`.
- `ffi.rs` gained statvfs, the one new C function: only `f_frsize` and
  `f_bavail` are read, at each family's offsets, from an 8 KiB buffer.
  NetBSD's link name is `__statvfs90`.  The header test checks the two
  offsets, their sizes (8 bytes) and that the struct fits the buffer
  (`room statvfs`), and the symbol: 54 facts and 10 symbols on Linux.
- `copy_in` refuses a file over `REPORT_MAX` instead of cutting it off,
  and says its size.
- `free_room` takes a 0 `f_frsize` as the room unread, a count over
  i64::MAX (a negative one cast) as none free, and reads no room on a
  32-bit build (its fields are 4 bytes there).
- Not done: no image carries this bko-rescue yet.

## What a snapshot's own layout changed

2026-11-26, holt-json.md's open question 15 (approved that day with its
recommendation; 134286f): each snapshot holds the machine's system.json,
and Disks plans from the chosen snapshot's own layout.

- On Disks, before the headers and the first plan, `layout_file` runs
  `bko-holt snapshot-layout OUT --repo URL --password-file FILE --snapshot
  ID [--install-id ID] --json` (`HoltCmd::SnapshotLayout`) under a gauge
  ("Reading this backup's layout", `SNAP_MS` 30 minutes since the review
  fixes, was 300 s), OUT the session's
  `layout.json`, the install ID the chosen machine's (none for a typed
  address).  Every snapshot is asked, the newest too: the stick's copy is
  the newest backup it was plugged in for, often older.
- It takes the document only from exit 0, `bko-holt-snapshot-layout` of
  the api's version, the snapshot asked, that machine, `bytes` OUT's
  size; then `luks_headers` is the count, and `header_dir` fetches the
  headers from the same snapshot against that layout.  Anything else
  wipes OUT and shows "this backup's layout couldn't be read" (Try again,
  Back, Report), with bko-holt's words.
- `no_system_json` (a backup from before the backup tool kept one) falls
  back to `stick --copy`, as before; nothing else does.  A bko-holt whose
  api `documents` lacks `snapshot_layout` isn't asked (`App::snapshot_layouts`).
- The layout is per snapshot: `layout_for` is the snapshot it was found
  for and `layout_own` whether it is that snapshot's.  `forget_disks`
  (another snapshot or machine) wipes it with the headers, and the next
  Disks finds it again.
- Words: a `header_mismatch` on the stick's copy says this backup holds no
  layout of its own and to choose the newest backup
  (`HEADERS_MISMATCH_STICK_TODO`); other header failures say to try again
  or report.  A stick without a layout for a backup that holds none says
  a newer backup holds it (`NO_LAYOUT_IN_BACKUP_WHY`, `_TODO`,
  `LAYOUT_NONE_TYPED_IN_BACKUP`); from a bko-holt that can't be asked,
  the words are as before.
- **Fixtures:** `record-snaplayout.py` records `snapshot-layout` from a
  real bko-holt and rustic-bko (holt-json.md's "What the snapshot's own
  layout built").  `make-disk-fixtures.py`'s `app-lovelace-luks-older` is
  app-lovelace-luks with that scenario's api document and its `02-older`
  (any snapshot) as `05-snapshot-layout`.  fake-bko-holt writes its `out`
  to OUT, doesn't watch it (the session's layout), and writes the
  document with this call's OUT, snapshot, `from`, `bytes` and `sha256`.
  The Rust tests' fake answers it from `Fake::snaplayout`, and panics on
  a call from a bko-holt whose api doesn't list it.
- **Tested** on czerny (Rust 1.85.1): cargo build without warnings,
  cargo test 301 + 15 passed (the older backup's own layout, then its
  headers, then the plan, never `stick --copy`, and the newest asked again
  after Back; `no_system_json` falling back, with the mismatch words; a
  refusal and a document that isn't as it says stopping on Disks with
  nothing left), abi/check.sh ok (54 facts, 10 symbols), pty-test.py,
  demo-test.py and app-test.py 0 failed (`test_disks_older_backup`:
  the layout and the headers from the backup chosen, its install ID, every
  load reading that layout, gone with the session), holt_schema.py 535
  checked, 0 problems.  No screen golden changed.
- **Review fixes** ("holt, rescue: review fixes for oq15"):
  - Disks says where the layout came from, first under the disks
    (`App::layout_note`).  When the snapshot's own differs from the
    stick's copy (`differs_from_stick`: `stick --copy` into the session's
    `stick-layout.json`, compared as JSON, wiped), "This backup's disk
    layout differs from the stick's copy; the backup's is used." (the line
    rescue-screens.md asks for).  When the stick's copy is used for a
    backup that holds none, "This backup holds no disk layout of its own
    (it was made before backups kept one): the stick's copy is used,
    written ..." with the stick's `written` in the machine's zone
    (stick-config.md's "Which copy wins", step 3).  A typed address, or a
    bko-holt that can't ask, says nothing.
  - A `header_mismatch` on the stick's copy says the backup holds none of
    its own only when it was asked and said so (`layout_none_in_backup`);
    from a bko-holt that can't ask, `HEADERS_MISMATCH_UNASKED_TODO` says
    this bko-holt can't read a backup's own.
  - A machine whose install ID can't be passed isn't asked: the stick's
    copy's words say the ID is bad (`LAYOUT_NO_ID`), not "bko-holt ...
    said".
  - `SNAP_MS` is 30 minutes: the archiver loads the repository's index
    first, which a big repository over a slow link takes minutes for;
    load's restore has no cap, and the gauge's Back stops it.
  - New tests: `a_backup_layout_unlike_the_sticks_says_so`, and the two
    older ones check the line (none when the layouts match; the stick's
    copy and its time on the fallback).  app-test's
    `test_disks_older_backup` now allows the one `stick --copy` to
    compare, after the backup's, into its own file, wiped.

## What a failed backup's mark changed

2026-12-07, holt-json.md's open question 22 (approved 2026-11-26 with its
recommendation; 26a79e4a): a snapshot whose read-back after the backup
failed stays in the repository, tagged `bko-unchecked` by the backup tool
(not built yet), and the stick's system.json says since when the
machine's backups hold their own (`layouts_since`, passed on by `stick
--json`).

- Snapshot: `Snap::unchecked` (`repo.rs`'s `UNCHECKED_TAG`).  Such a row's
  tag column says "unchecked" (`UNCHECKED`), before "newest" and its
  other tags; when the list has one, a line under it says what it means
  (`UNCHECKED_AFTER`).  When the newest is unchecked, the focus starts
  on a row that chooses nothing (open question 28, below).
- Disks: `layout_missing` in `layout.rs`.  When `snapshot-layout` says
  `no_system_json` for a snapshot that's tagged, or at or after the
  chosen machine's `layouts_since` (`Machine::layouts_since_secs`; one it
  can't read is the earliest time), the problem screen "this backup's
  layout is missing" (`layout_missing`: Back, Report, no Try again), never
  the stick's copy.  A backup before it, or a machine with none, falls
  back as before; a typed address has no `layouts_since`, so only the tag
  tells there.
- Fixtures: `app-lovelace-unchecked` and `rustic/unchecked`
  (make-disk-fixtures.py); the Rust tests' `Fake::snapshots`.
- Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 312 + 15 passed (`an_unchecked_backup_is_marked_and_never_planned_from_the_sticks`,
  `a_backup_since_layouts_since_must_hold_its_own`,
  `layouts_since_as_a_time` new), abi/check.sh ok, pty-test.py,
  demo-test.py and app-test.py 0 failed (`test_disks_unchecked` new),
  holt_schema.py 0 problems.  No screen golden changed.
- The review (4edd89f8): `a_backup_at_layouts_since_itself_must_hold_its_own`
  pins the default that a backup at `layouts_since` itself counts as
  since, and one a second before falls back (cargo test 313 + 15 on
  czerny); bko-holt now reads a null `layouts_since` as none, so such a
  machine is no longer unreadable.  A stick from before this knows
  nothing of the tag or the time: holt-json.md's open question 32, built
  2026-12-08 (below, "What open question 32 built").

## What open question 28 built

2026-12-07, holt-json.md's open question 28 (the user's design; 4c472ad1):
when the newest backup is tagged `bko-unchecked`, Snapshot's list gets a
first row "(none: choose a backup)" with the focus.

- `snapshot()` in `app/mod.rs`: `none_row` is 1 when the newest is
  unchecked.  The row is a blocked row of the radio (`Radio::blocked`),
  so the full screen and plain mode say why on OK and ask again, as
  Machine does for a machine that can't be chosen.  The answer's index
  is taken back by `none_row`; an answer on the row itself stays.
- Strings (`strings.rs`, the defaults chosen, each in one place):
  `NONE_ROW` "(none: choose a backup)", `NONE_ROW_WHY` "This row chooses
  no backup.  Pick one of the backups under it.", and `NEWEST_UNCHECKED`
  "The newest is marked unchecked, so none is chosen for you." in place
  of `NEWEST_USUAL`.  Plain mode lists the row too, as 1), so a user who
  types 1 for the newest is told.
- Tests: `a_newest_unchecked_backup_gets_a_row_that_chooses_nothing`,
  `a_lone_unchecked_backup_gets_the_row_too`,
  `plain_mode_says_the_row_chooses_nothing` (new), and
  `an_unchecked_backup_is_marked_and_never_planned_from_the_sticks` now
  checks that a checked newest has no row and keeps the focus.  The
  test Ui (`Shots`) keeps a blocked row's notice screen.  Goldens
  `app-snapshot-unchecked`, `app-snapshot-none-chosen`,
  `app-plain-snapshot-unchecked`.
- Fixtures `rustic/unchecked-newest` (the newest tagged) and
  `rustic/unchecked-only` (that one alone), by make-disk-fixtures.py.
  app-test.py's `test_snapshot_newest_unchecked` and
  `test_snapshot_lone_unchecked`: the row focused, Enter says why and
  stays, Down and Enter take the newest, whose layout is missing there;
  `test_disks_unchecked` now checks there's no row.  pty goldens
  `app-snapshot-unchecked`, `app-snapshot-none-chosen`,
  `app-snapshot-lone-unchecked`.
- Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 334 + 15 passed, abi/check.sh ok, pty-test.py, demo-test.py and
  app-test.py 0 failed, holt_schema.py 554 checked, 0 problems.  No
  existing golden changed.
- The demo (`--demo`) has no Snapshot screen, so nothing changed there.
  A stick image built before this lacks the row: the next image round's
  rescue-bin brings it.

## What open question 32 built

2026-12-08, holt-json.md's open question 32 (approved 2026-12-07, the
recommendation; b90af307, bko-holt's half 385dda00): a stick whose
bko-holt doesn't pass `layouts_since` on.

- `App::holt_since` (`app/mod.rs`): the api's `features` list
  `layouts_since` (`SINCE_FEATURE`).  `Api` reads it beside
  `fit_per_disk`.
- Disks (`layout_file` in `layout.rs`): for a backup that holds no layout
  of its own, when `holt_since` is false and the chosen machine's row has
  no `layouts_since`, the stick's copy is still used, and the line is
  `layout_from_stick_unsure` (`strings.rs`): the stick's bko-holt can't
  say when the machine's backups began to keep one, so this backup may be
  one whose check failed, and a newer image on the stick can tell.
  Otherwise the line is `layout_from_stick`, as before.  A default
  chosen: the stick's copy, not a refusal, since refusing would block
  every backup from before the backup tool on such a stick.
- Fixtures: `app-lovelace-nosince` (make-disk-fixtures.py's
  `lovelace_nosince`); `since_feature` adds `layouts_since` to the other
  app-lovelace scenarios that list `snapshot_layout`.
- Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 335 + 15 passed
  (`a_bko_holt_without_layouts_since_says_it_cant_tell` new),
  abi/check.sh ok, pty-test.py, demo-test.py and app-test.py 0 failed
  (`test_disks_nosince` new), holt_schema.py 575 checked, 0 problems.
  No screen golden changed.
- Waits on RT9: the image round's check that rescue-bin and holt-bin go
  together ("The set and the images", above).

## What open question 47 built

2026-12-08, holt-json.md's open question 47 (approved 2026-12-08, the
recommendation; db8ebd35): one passphrase typed at start-up prompts in
two layouts.  holt-json.md, "What open question 47 built", has the
whole of it.

- `keyboard::moved_chars` (`app/keyboard.rs`): the characters of a
  passphrase on other keys in two of the prompts' layouts, for the pairs
  this stick knows: plain US against de, at or ch, from the main keys'
  plain and Shift levels (`KEYS_US`, `KEYS_DE`, `KEYS_CH`).  Each once,
  in Unicode's order.  Empty for any other pair.
- `review::keys_differ`: in `passphrase`, after the length check and
  before the key file is written, for a new passphrase only.  The
  screen "Keys that differ at start-up" (`strings::keys_differ`,
  `strings::moved_list`): < Type another > asks again with a notice
  (`PASS_TYPE_ANOTHER`), < Keep this one > goes on.  Never refused.
- Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 344 + 15 passed (`the_characters_that_move`,
  `the_moved_characters_named`,
  `a_passphrase_whose_keys_differ_is_warned_of`,
  `a_passphrase_whose_keys_differ_may_be_kept` new; golden
  `app-passphrase-keys-differ` new), abi/check.sh ok (54 facts, 10
  symbols), pty-test.py, demo-test.py and app-test.py 0 failed,
  holt_schema.py 610 checked, 0 problems.  No other screen golden
  changed.
- Waits on an image round: rescue-bin with it on the sticks, and
  backups whose dump has `prompts` (a holt-bin release).
- Review fixes (3e0819eb): `moved_chars` returns a `Moved`: the
  characters on other keys, those US has no key for (`untyped`), and
  `partial` when a layout's keys aren't known.  `keys_differ` names the
  two groups apart; `moved_list` names any character but printable
  ASCII by its code too.  Four new tests; cargo test 348 + 15 passed.

## What open question 34 built

2026-12-08, holt-json.md's open question 34 (approved 2026-12-07, the
recommendation; bko-holt's half 3f96935f, this half 6072e989): two
start-up prompts in different layouts.

- `keyboard::key_prompt` (`app/keyboard.rs`): a plan key's layout at
  start-up from the dump's `keyboard.prompts`: the entries of its kind (a
  kept header's is `luks`) whose `name` is one of the key's `names` or
  whose `device` is one of its `devices` (`plan::Key` reads `devices`
  now).  `At::Layout` when they agree, `At::Differ` (in the prompts'
  order) when they don't, `At::Unknown` when one has no layout or
  `guessed_us`'s US.  No
  `prompts` (a dump before it, or null) gives `boot_prompt`'s one
  answer, as before.  A list that names the key nowhere gives
  `At::NotAtStart` (review fixes, 08fe790f): no start-up prompt asks it, so
  no offer, and the line says it is typed later, in the layout set then
  (`strings::kb_not_asked_at_start`).  First it took `boot_prompt`'s
  answer.
- The offer (`boot_keyboard` in `review.rs`) moved from `after_disks`
  into `passphrase`: before each passphrase, once for each key
  (`App::boot_offered` is the keys' kind and group, as bko-holt groups
  them, since the review fixes; cleared as before).  Back
  from it goes to the step before, as before.  With more than one
  passphrase its text names what this one opens
  (`strings::passphrase_for`: "the passphrase for /srv").  `At::Differ`
  is never offered; the passphrase line says it
  (`strings::kb_start_differs`).
- Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 338 + 15 passed (`each_key_from_the_prompts`,
  `each_passphrase_gets_its_own_prompts_layout`,
  `one_passphrase_at_two_layouts_is_said_not_offered` new; golden
  `app-boot-keyboard-second` new), abi/check.sh ok (54 facts, 10
  symbols), pty-test.py, demo-test.py and app-test.py 0 failed,
  holt_schema.py 575 checked, 0 problems.  No other screen golden
  changed.
- Review fixes (08fe790f): `a_key_no_prompt_asks_gets_no_offer` and
  `same_group_other_kind_is_offered_again` new, `each_key_from_the_prompts`
  changed.  On czerny: cargo build without warnings, cargo test 340 + 15
  passed, abi/check.sh ok, pty-test.py, demo-test.py and app-test.py 0
  failed, holt_schema.py 588 checked, 0 problems.  No screen golden
  changed.
- Waits on an image round: rescue-bin and holt-bin with it on the
  sticks, and backups whose dump has `prompts` (a holt-bin release).

## What the staging root changed

2026-11-26, holt-json.md's open question 14 (approved that day with its
recommendation; built for reference, 289e231): how the backup tool puts
the headers and system.json in the snapshot.  Nothing in bko-rescue
changed.

- The snapshots bko-rescue reads are made from a staging root in RAM
  (stick-config.md, "LUKS2 headers in the backup", step 2): the system's
  paths at the tree's top, `/.bko-holt/luks-headers/FILE` and
  `/.bko-holt/system.json` beside them, by both archivers.
  `testvm/rescue/stage-test.py` proved that `snapshot-layout` and
  `luks-headers`, as bko-rescue runs them (rustic-bko), read both kinds
  back, and that load's globs leave `/.bko-holt` out of the restore.
- A restic-bko backup's snapshot `paths` is the staging path
  (`/run/bko-holt/stage/root`, and `/run/bko-holt/stage/root/sub` for a
  `SNAPSHOT:/sub` backup since the review fixes), not `/`.  bko-rescue
  reads no `paths` (`repo.rs`'s `snap`: ID, time, hostname, tags, size),
  so Snapshot shows the same.  The review fixes ("rescue, holt-json,
  stick-config: review fixes for oq14") changed nothing in bko-rescue
  either.

## What the backup off Linux changed

2026-12-07, holt-json.md's open question 23 (approved 2026-11-26 with its
recommendation; built in both forks, unreleased): off Linux the backup
tool stages nothing, and the archiver adds `/.bko-holt/system.json` and
the headers itself (`--add-file PATH=FILE`; stick-config.md, "LUKS2
headers in the backup", step 2, sub-step 10).  Nothing in bko-rescue
changed.

- The tree is the same shape as a staged one: the system's paths at the
  top, `/.bko-holt` beside them, made mode 0700.  So `snapshot-layout`,
  `luks-headers` and load's globs are expected to read it as they read a
  staged one (stage-test.py ran them on a staged tree); not yet run on
  an `--add-file` snapshot.
- No Haiku backup is made off Linux yet (holt-json.md's open question
  29), so bko-rescue meets none.
- A restic-bko backup made off Linux has `paths` `["/"]`, not the staging
  path.  bko-rescue reads no `paths`, so Snapshot shows the same.
- A mount point not backed up keeps the mounted file system's root's
  mode, owner and times, not the directory under it (no bind off Linux).

## What the stick's reason for no layout changed

2026-11-26, holt-json.md's open question 18 (approved that day with its
recommendation; 547cec4): each machine row of `bko-holt stick --json`
says whether its system.json carries the layout (`layout`: present, left
out with the code and size, or none).

- `stick.rs` reads it into `OnStick`; a row without it (an older
  bko-holt) is `Unknown`, and nothing new is said.
- Machine: choosing a machine whose layout is left out or none shows "No
  disk layout on this stick" before the password (`mod.rs`'s
  `no_layout_notice`): why, from the row (`strings.rs`'s
  `left_out_why`); what the backup gives (`FROM_BACKUP` when bko-holt
  reads a snapshot's own layout, else `NOT_FROM_BACKUP`); and the advice
  for that code alone (`Machine::no_layout`): `ADVICE_ROOM` for
  `stick_full`, `ADVICE_TOO_BIG` for `system_too_big`, `ADVICE_NONE` for
  none, nothing for a code bko-holt doesn't name.  Go on, Shell, Back
  (Back stays on Machine).  The machine stays choosable: the backup may
  hold its own layout.
- Disks: the `no_layout` problem's what-to-do is the first sentence it
  had, then the same advice (`no_layout_todo`), in place of "if bko-holt's
  words say the stick had no room".  Unknown keeps the old words, so no
  golden screen changed.
- Tested: `a_machine_whose_stick_holds_no_layout_is_said_before_the_password`,
  `disks_gives_the_advice_for_the_reason_the_stick_said`, and app-test.py's
  `test_machine_no_layout` (golden `app-machine-no-layout.utf8-colour`), on
  the recorded `stick-left-out` scenario.
- Review fixes ("holt, rescue: review fixes for oq18-19"; holt-json.md's
  "What the review of open questions 18 and 19 changed"):
  - For `system_too_big` the words never offer another stick: the
    Machine notice without a backup's own layout says
    `NOT_FROM_BACKUP_TOO_BIG` (a stick with a newer image), and Disks'
    first sentence is `NO_LAYOUT_ON_STICK_FIRST_TOO_BIG` or
    `NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG` (`Machine::layout_too_big`).
  - Back or Shell from the notice keeps the pick: Machine's focus is on
    the machine picked (`machine_focus`).
  - A row `none` says "the file this stick keeps for it (its
    system.json)", not "its settings"; `FROM_BACKUP` says a backup can
    hold its own copy of the layout.  The golden
    `app-machine-no-layout.utf8-colour` was re-blessed for that sentence
    alone.

## What RT10o's open stage changed

Built 2026-12-07 with holt's `open` stage (holt-json.md's "What RT10o
built"):

- `plan::Status` reads status's `resume.stages` (`resume_stages`: only
  `plan::GO_ON_STAGES`; a stage it doesn't know is no Go on, with a
  reason) and `earlier`: the targets `ours`, not `same_identity`, not
  `recorded`.  `work_found` counts them when partition's row is done
  (`found_earlier`), so after a reboot Resume is offered and a resume's
  passphrase is asked once.
- Go on's runs (`App::runs_of`) are `resume.stages`, each `--only STAGE
  --commit`; from a bko-holt before RT10o (no `stages`), status's `next`
  to close as before.  Review's plan names `erase_required` for the disks
  this session has no record of; when Go on opens first, Review passes
  over it (open's own gate, `open_refused`, is asked of bko-holt when it
  runs).  Review's "goes on from" names "Open the disks"
  (`demo::stage_label`).
- The Restore's rows: `open`'s events go on assemble's row
  (`restore::row_of`), and the rows Go on doesn't run are as status says
  (`before_go_on`): ticked when done, else "nothing to do".  Try again
  runs `resume.stages` whenever Go on is offered with them (when it
  opens, and since audit review P-1 also mount, boot, close when the copy
  is complete and only the boot stage failed before the tree was
  unmounted or closed: the copy isn't made again; `--erase` only when
  they begin with partition and that Review erased), else from `next` to
  close; and an `all_done` status after a
  reboot (its close row reads done when nothing is open) isn't taken as
  Done while `earlier` names a target, nor while `resume.why` gives a
  reason Go on can't run (a target bko-holt can't tell from the source's
  own disk: nothing open could take, so `all_done` is true; audit list
  A, entry 1): Try again shows those reasons and runs nothing.
- Tests: `go_on_after_a_reboot_opens` (plan.rs) and the app test
  `go_on_after_a_reboot_opens_first` on the new scenario
  `app-rec-reboot` (make-disk-fixtures.py's `reboot()`: app-rec-debian13
  after a reboot, the open stage's events built, not recorded);
  holt_schema.py knows `resume.stages`.
- Not changed then: Cancel?'s and Power off's words still said a restart
  means starting again (holt-json.md's open question 40; since 2026-12-09
  they say it "may have to start again from the beginning").
- RT10o's review (holt-json.md's "RT10o's review fixes"): `earlier`
  needs status's `resumable` true (known to be another disk than the
  source's own; a bko-holt without the field gives none), so a disk
  bko-holt can't tell from the source's never offers Go on; and when Go
  on opens, Review passes over the plan's `remake_after_restore` too (in
  the same session after close, the plan has assemble run again, which
  Go on never runs), and over `only_copy` where none of its stages is
  partition, assemble or format.  Tests: plan.rs
  `go_on_after_a_reboot_opens` (no
  `resumable`, or false: no `earlier`), the app test
  `go_on_after_a_close_opens_first` on the new scenario `app-rec-closed`
  (make-disk-fixtures.py's `closed()`).  Practice mode can't go on after
  a reboot: `--only open` adopts nothing there, so mount's dry run
  refuses (`erase_required`); it fails closed.

## What RT13 built

Built 2026-12-19 on the branch `bko-rescue` (the user's Mac), from
`origin/main` at 1313847f.  No image has been built with it: the next image
round's (Bigfoot's) are the first.

**The launchers.**  The three consoles (`stick/layer/usr/lib/backotter/console`
for Linux, `stick/bsd/console` for FreeBSD, NetBSD, OpenBSD, DragonFly and
illumos, `stick/haiku/console`) are bko-rescue's launchers.  The gettys,
SMF and Haiku's boot job don't change: they still start `console`, which
runs bko-rescue as a child (never `exec`, so OpenBSD's `console-screen`
and `console-serial` checks and illumos' find the script on the console),
then `stty sane` (nothing else can after a SIGKILL), in a loop.  Ctrl-C
while it runs is bko-rescue's: the launcher traps SIGINT with a handler,
which a child doesn't inherit as ignored.  Each console first:

- **Size.**  A line that says 0x0 gets `stty rows 24 columns 80`.  illumos'
  stty has no `size`: the figures come from `stty -a` there.  Haiku's serial
  pty starts at 80x25: `on-serial.py` sets 80x24 on it (`TIOCSWINSZ`), and
  the console sets 80x24 again on any vt100 line that isn't.
  `illumos/on-tty` leaves the size to the console.
- **TERM** where getty gave none (NetBSD's getty with `lo=` passes an empty
  environment, "What RT3 found"): `wsvt25` on `ttyE*`, else `vt100`.
- **Fonts** where a tool exists.  Linux: on a framebuffer VT, the tallest
  `Uni2-Terminus` font (console-setup's, with kbd's `setfont` and
  `showconsolefont`, both on the image) taller than the one in use that
  still leaves 80x24 (`pick_font`; nothing on VGA text or a serial line).
  The size of the font in use comes from `showconsolefont -i`, which the
  image's kbd (2.6 and later) prints as `8x16x512`, older kbd as `Font
  width`/`Font height` lines; both are read.  The `plymouth` branch's PL7
  (2026-12-20; plymouth.md, "Console font", OQ20) added two rules.  The
  32x16 doubled (`setfont -d`, 64x32 cells) is the first pick when it still
  leaves 80x24, with the plain pick after it for a kernel or setfont that
  refuses it; `set_font` loads the first that loads.  So 3840x2160 gives
  120x33 and 2560x1600 80x25, doubled, while 2560x1440 and 1920x1080 keep
  the plain 32x16.  And the pick steps down: normally it only goes taller
  than the font in use, but when that font already leaves less than 80x24
  (the doubled one picked on a large screen, and the screen since come up
  at 1920x1080: 60x16) it goes by the pixels alone, smaller fonts too.
  FreeBSD: on vt(4) on a framebuffer, `terminus-b32` or `spleen-12x24` by
  `vidcontrol -f`, unless the loader picked a font already (`kenv
  screen.font`: loader.efi picks one for the screen itself, and a pick from
  cells alone could make it smaller).  None elsewhere: NetBSD's and
  OpenBSD's rasops pick their own, DragonFly's syscons has none wider than
  8 pixels, illumos' tem picks its own, Haiku's Terminal is a window.
- **Kernel messages** (Linux): `dmesg -n 1` (Risks), so a USB disk going
  away doesn't write over the screen; a panic still shows.  The BSDs are
  left as they were.
- **The shell's `$ENV`**: a file in RAM (`/run/backotter/shell-env`, on
  the BSDs and illumos `/var/run/backotter/shell-env`, on Haiku
  `/boot/system/var/run/backotter/shell-env`) that bko-rescue's shell
  reads (bash through its start-up file, "The shell" below; `/bin/sh -i`
  itself): the alias `menu` (the console's menu) and a line
  saying so, in an interactive shell only.  NetBSD's sh reads `$ENV` when
  it runs a script too, and the console run as `menu` then took its own
  `menu() {` for the alias (found on the image, below); the BSD console
  also unaliases `menu` first.  `$BKO_MENU` (`console --menu`) is the same
  command, for scripts: the tests run `exec $BKO_MENU`.

**The shell** (2027-01-01).  bko-rescue's shell key (`s`) opens bash with
TAB completion and the `menu` alias, where the image has bash and
BackOtter's start-up file for it, `stick/layer/usr/lib/backotter/bashrc`:
`/usr/lib/backotter/bashrc` on Linux, `/usr/local/lib/backotter/bashrc` on
the four BSDs.  That file is the switch: no file, no bash.  The shell is
`bash --rcfile FILE -i`.  What a person gets:

| Image | bko-rescue's `s` | The menu's 1) Shell | `bash` typed at a root shell |
|---|---|---|---|
| Linux | bash, completion, `menu`; Ubuntu's `~/.bashrc` (prompt, aliases) first | `bash --login`, as before: completion from Ubuntu's `/etc/profile.d`, no `menu` | Ubuntu's own: no completion |
| FreeBSD, NetBSD, OpenBSD, DragonFly | bash, completion, `menu` | the same bash; before, a login sh | completion too (`/root/.bashrc` reads the file) |
| illumos, Haiku | `/bin/sh -i` and `menu`, as before | as before (`/bin/sh -l`; Haiku `/bin/bash -l`) | as the system has it |

What holds, and the test that says so (`testvm/test2/tests/test_console_launcher.py`
where no other is named):

- bash only with the start-up file there; else, or when bash doesn't run
  (a missing library), the sh of before: `sys.rs`'s
  `the_shell_is_bash_only_with_our_start_up_file`, and for the menu
  `test_shell_is_bash_only_with_the_start_up_file`.
- The alias works, its line comes once, TAB completes, and nothing goes to
  stderr, also when the file is read twice: `Bashrc`'s
  `test_the_alias_its_line_once_and_completion`, `test_the_bsds_bashrc_line`
  and `test_linux_reads_the_users_own_first_and_no_loop`; a typed TAB in
  `BsdMenuShell`.
- It says nothing when the completion, `$ENV` or the home folder is
  missing: `test_it_says_nothing_when_something_is_missing`.
- A script gets none of it: `test_a_script_gets_nothing`.  No system's
  `/bin/sh` and no root login shell changes.
- Of `$ENV` it reads the console's file alone: FreeBSD's `~/.profile` sets
  `ENV=~/.shrc`, whose `bind` lines are its sh's and errors in bash
  (`test_another_env_file_is_left_alone`).
- On DragonFly's screen (`cons25`) bracketed paste is off: syscons doesn't
  know `ESC [ ? 2004 h` and would show its `2004h` before each prompt.
  Elsewhere it is bash's default, on
  (`test_no_bracketed_paste_on_dragonflys_screen_alone`).  Known fault, in
  looks only: nano sends such a code itself, so a stray `2004l` stands before
  the first prompt after nano there.
- On DragonFly's serial line the shell's `TERM` is `vt100`, not getty's
  `dialup`, a terminal that can't move the cursor: nano and less don't work
  with that (`test_dragonflys_serial_line_gets_a_terminal_with_a_cursor`).
  The `/bin/sh` it falls back to keeps `dialup`.
- The BSD console's PATH has NetBSD's `/usr/pkg/sbin` and `/usr/pkg/bin`,
  last, and only there: `test_path_has_netbsds_packages_last_and_only_there`.

The menu's Shell on the BSDs is no login shell any more, so `/etc/profile`
and `~/.profile` aren't read there (FreeBSD's sets `PAGER`, for one).  The
tests type their checks in the system's own sh all the same: after item 1,
boot-test.py's `TO_SH` goes from bash to it with `exec` (and does nothing
on an image without bash), for img-boot.py, ro-boot-zoo.py and spike.py
too.  bash's prompt ends as sh's does (`# `), so `to_menu` and the other
drivers needed no change.

Tried 2027-01-01 in the i20261231 Linux image's own userland (bash 5.3.9,
bwrap on cinqcent, no boot), with the new bko-rescue, console and
start-up file: the shell, TAB, `menu` there and back, item 1 and back; the
same with the BSD console, dash as its sh; and the fall back to sh.

Tried the same day, with the i20261231 images' own files:

- The BSDs, in test guests, each in a chroot of its image's root (FreeBSD
  15.1, NetBSD 11.1, OpenBSD 8.0, DragonFly 6.4): `stick/bsd/tools.sh`, then
  the menu's shell with its TAB completion and `menu`, nano, and rsync (also
  over SSH).  This found two faults: `tools.sh` stopped on FreeBSD 15, and
  nano and less didn't work with DragonFly's `TERM=dialup`.  Both are mended,
  and the mended files passed on those two systems.
- Linux, in a chroot on cinqcent (no guest, no boot), on the two published
  layers: the package step and its checks.

**No image with these tools has been built yet.**  ("More tools", below, has
what was started in QEMU.)

What all the tools of 2027-01-01 and 2027-01-02 add, in one total for each image:

| Image | More | Of that, ddrescue and smartctl |
|---|---|---|
| Linux (amd64) | 3.5 MiB, for the layer and for the image | - |
| Linux (arm64) | 3.5 MiB, for the layer | - |
| FreeBSD | 13.0 MiB | 1.2 MiB |
| NetBSD | 12.1 MiB | 1.3 MiB |
| OpenBSD | 9.6 MiB | 1.3 MiB |
| DragonFly | 15.2 MiB | 1.2 MiB |

The BSDs' figures are for the root, measured on the image's own kind of file
system (UFS, FFS).  Each root still has the free space that its `build.sh`
asks for.  Linux's for arm64 is from packing the layer with and without the
tools, both without BackOtter's programs and the bcachefs module: 13,324,288
and 9,695,232 bytes.  The size of the arm64 image isn't worked out.  Linux's
for amd64 is from packing the i20261231 layer again with the tools:
47,587,328 bytes, before 43,950,080.  From that the image is worked out, not built, at
1,273,364,480 bytes (1214.4 MiB).  x13's stick has room for 1225 MiB, as its
partition 4 starts there: 10.6 MiB would stay free.  New BackOtter
programs or a new base change that, so look again at the next build.

Where the images differ:

- Linux: less is now the pager that `systemctl` and `journalctl` open (it was
  `more`); `q` leaves it.
- OpenBSD and DragonFly: rsync has no `-A` (ACLs) and no `-X` (extended
  attributes).  OpenBSD's, the package's minimal flavour, has no zstd
  compression either.
- NetBSD and DragonFly: nobody signs their packages.  The check is HTTPS and
  the checksums on the same server.  FreeBSD's, OpenBSD's and Ubuntu's are
  signed.

**More tools** (the user, 2027-01-02: eight more).  They are for whoever
sits at the console.  No program of BackOtter's runs them, and none starts
by itself.

| | What for | Commands | Images |
|---|---|---|---|
| 1 | is the disk failing? | `smartctl` (names and options differ on the BSDs: see below) | Linux and the four BSDs |
| 2 | copy a failing disk | `ddrescue` (GNU's; OpenBSD's needs the disk's size: see below) | Linux and the four BSDs |
| 3 | reach a NAS: Windows (SMB) and NFS shares | `mount -t cifs`, `mount -t nfs` | Linux |
| 4 | look at NVMe disks | `nvme` | Linux |
| 5 | make, check and mount NTFS and exFAT | `mkntfs`, `ntfsfix`, `ntfs-3g`, `mkfs.exfat`, `fsck.exfat` | Linux |
| 6 | see and set ACLs and extended attributes | `getfacl`, `setfacl`, `getfattr`, `setfattr` | Linux |
| 7 | what keeps a disk busy? | `lsof`, `fuser`, `killall`, `pstree` | Linux |
| 8 | partitions, and a disk's settings | `parted`, `hdparm` | Linux |

The illumos and Haiku images have none of them.  **No image with them has
been built yet**: they come with the next full build of each image.

A share on a NAS, on the Linux image, in a folder of its own.  For a Windows
(SMB) share, which asks for the password:

```
mkdir /run/nas
mount -t cifs //192.168.1.10/backups /run/nas -o username=anna
```

For an NFS share:

```
mkdir /run/nas
mount -t nfs 192.168.1.10:/volume1/backups /run/nas
```

To only read, add `,ro` after the name, or `-o ro` to the second.
`umount /run/nas` ends either.

**Mount nothing on `/mnt` itself.**  BackOtter's programs make their own
folders there (`/mnt/bko-target` and others).  On a share that can be written
they would land on the NAS.  On one that is read-only a restore can't make
them, and it gets there only after it has erased the disks.

What is off on the Linux image, and why.  The layer's build stops if one of
these doesn't hold (`tame_tools` and `check_tools` in
`build-backotter-layer.sh`), and every booted image is checked again
(`user-tools`, `user-tools-off`, `user-tools-mounts`, `ro-boot-udev-masked`
and, on arm64, `user-tools-fuse` in `stick/linux/checks.sh`):

| Off | Else |
|---|---|
| `smartd` (masked) | it would watch the PC's disks from boot on |
| hdparm's udev rule and its sleep hook | they would send a power setting to the PC's disks |
| NVMe over the network: three units and a udev rule (masked) | disks that nobody asked for could be attached |
| `rpcbind`, `nfs-client.target`, `uuidd` (not started at boot) | port 111 would be open to the network from boot on |
| ntfs-3g's mount helpers (removed) | every `mount -t ntfs`, `bko-store`'s too, would go through FUSE instead of the kernel's driver |
| setuid root on `ntfs-3g`, `mount.nfs`, `mount.cifs` and, on arm64, `fusermount3` (amd64's is the base's own, and stays as it was) | programs that run as root for any user; here only root uses them |
| `/etc/nvme/hostnqn` and `hostid` (removed) | they are made from the build host's hardware number, and every stick would have the same |

A running stick can still upgrade a package from Ubuntu, by itself too.  So
dpkg is told to leave out the mount helpers and the sleep hook
(`/etc/dpkg/dpkg.cfg.d/50-backotter-tools`), and to keep the three or four
programs without setuid (`dpkg-statoverride`).  An upgrade of `nvme-cli` may make
the two NVMe names again: from the PC that the stick runs on, and only until
it is switched off.

To install a package into an installed system from the stick, use
`chroot DIR dpkg -i ...`, not `dpkg --root=DIR`.  The latter goes by the
stick's own settings: without a word it leaves the same files out of that
system too, and the firmware that the stick leaves out.

What that means at the console, on Linux:

- `mount /dev/sda3 /run/win` opens an NTFS with the kernel's driver, as before.
  `ntfs-3g /dev/sda3 /run/win` is the other way.  (Make the folder first.)
- On the arm64 image (kernel 7.0) that mount is read-only, and so is
  `mount -t ntfs`.  To write there, use `mount -t ntfs3` or `ntfs-3g`.
- One type in `fstab` works that failed before: `fuse.ntfs-3g`, by
  `mount.fuse3` (the base's own on amd64).  `ntfs` and `ntfs3` are as they were.
- So bko-holt could now mount an `fstab` line of that type too, where such a
  mount failed before.  It does so only for an NTFS that it finds in place on a
  disk it doesn't partition in that run, and what the backup has under that
  folder then goes back into it.  This is read from the code; nobody has run it.
- `ntfsfix` marks the NTFS for a check by Windows.  On amd64 a plain `mount` then
  refuses it, as it does any NTFS with that mark ("wrong fs type, bad option,
  bad superblock").  Use `mount -o ro` or `mount -t ntfs`, or clear the mark with
  `ntfsfix -d`.  On arm64 a plain `mount` still works, read-only, and it is
  `mount -t ntfs3` that refuses.
- An NFS 4 mount needs no service.  An NFS 3 mount starts `rpcbind` and
  `rpc-statd` by itself, and port 111 then stays open until you
  stop them: `systemctl stop rpc-statd rpcbind.socket rpcbind.service`.
  An upgrade of `nfs-common` later in the same boot can start them again.
  You get NFS 3 with `-o vers=3`, and also without it from a NAS that has no
  NFS 4: `findmnt /run/nas` then shows `vers=3`.  With `-o vers=4` the
  mount fails instead.  With `-o vers=3,nolock` the services don't start.
- `smartctl` needs no `smartd`.

On the BSDs only `smartctl` is taken from smartmontools, and no `smartd`.
`smartctl --scan` lists the disks by the names it takes.  What to know there:

- **DragonFly, SATA disk: add `-d sat`**, as in `smartctl -d sat -a /dev/da0`.
  Without it smartctl doesn't read the disk's SMART data, and `smartctl -H`
  says "OK" all the same.
- DragonFly, NVMe disk: smartctl can't read it.  Use `nvmectl info nvme0`.
- FreeBSD, NVMe disk: name the controller, `/dev/nvme0`, not `/dev/nda0`.
- NetBSD: `/dev/wd0` or `/dev/nvme0`.  OpenBSD: `/dev/sd0c`.
- OpenBSD, NVMe disk: if its health can't be read, add `-d nvme,0xffffffff`.
- **OpenBSD: give ddrescue the disk's size.**  It can't find it out, and on a
  disk with many errors it then stops early, with most of the disk not copied.
  Use the raw device (`/dev/rsd1c`), as it has no `-d` there.
  The size in bytes is the two numbers of the first line, multiplied:

```
disklabel sd1 | grep -E 'bytes/sector|total sectors'
ddrescue -s $((512 * 32768)) /dev/rsd1c copy.img copy.map
```

The tests without an image are `testvm/test2/tests/test_linux_tools.py`.
Tried 2027-01-02, not with a built image:

- Linux, amd64 (Ubuntu 26.10), on the i20261231 image's own two layers: the
  builder's package step, `tame_tools` and `check_tools`, as they are now.  Then
  that system was started in QEMU with the image's own kernel and initrd, from
  a plain ISO data disk.  All the image's checks for a CD passed there, and each
  fault put in on purpose was found.
  Its SATA and NVMe disks were the same, byte for byte, before and after.
- There, for real: smartctl and `nvme` on QEMU's disks; ddrescue on a disk
  with a hole; parted; making and checking NTFS and exFAT; ACLs; `lsof` and
  `fuser`; SMB 3.1.1, NFS 4.2 and NFS 3 shares, with a server that
  has only NFS 3 too.
- There too, the packages installed again over the tamed system, as an
  upgrade does.  No removed helper or hook came back, and nothing was setuid
  again.  Only `nvme-cli` made its two names again, as said above.
- Linux, arm64, on the newest arm64 base, as no arm64 image is published: that
  is Ubuntu 26.04, with other library names (`libntfs-3g89t64`) and no fuse3.  In a
  chroot, the package step, its checks, and the packages installed again, all
  with the same result as on amd64.  Then a small boot in QEMU, with the base's
  own kernel but without systemd: `user-tools`, `user-tools-fuse`,
  `user-tools-mounts` and `ro-boot-udev-masked` passed, and the NTFS mounts were
  as said above.
- The four BSDs, in test guests, each in a chroot of its i20261231 image's
  root: `stick/bsd/tools.sh`, the menu's shell, and the image's two checks,
  which failed as they should without a tool.  smartctl ran on QEMU's SATA and
  NVMe disks.  ddrescue copied a disk with bad sectors, its map named
  just those, and a stopped copy went on from its map.
- Not tried, on any of them: a built image; real disks, failing ones above all.
- Not tried on Linux: the layer's build from start to end, with the bcachefs
  module; a start by GRUB, with UEFI or Secure Boot, or run from RAM; a backup or
  a restore with the new system; a disk that has hdparm's power setting; NVMe over
  a network; SMB and NFS with Kerberos; an upgrade to a newer version, by
  itself or by hand.
- Not tried on arm64 besides: a normal boot with systemd, and so
  `user-tools-off` and `menu-bash` as a whole; SMB and NFS mounts; `smartctl`,
  `nvme` and `hdparm` on a disk; a real arm64 PC.
- Not tried on the BSDs: USB disks, and disks behind a RAID controller; on
  OpenBSD, ddrescue's `-s` in bytes, as shown above (it ran with `-s 32768s`, in
  sectors).

**The menu stays.**  bko-rescue restores from a repository; the old menu's
other items are the stick's.  What the menu offers that bko-rescue doesn't:

| The menu's | bko-rescue | Kept reachable by |
|---|---|---|
| The status screen: network addresses, the disks, the RAM line (run from RAM, low-RAM mode), the remote-access note, the failed-units line (since PL7 on the `plymouth` branch), a run on another console | none of it | the menu, as before |
| 1) Shell (Linux, illumos, Haiku: a login shell; the BSDs: the same bash as `s`) | `s`: bash with completion on Linux and the BSDs, `/bin/sh -i` on illumos and Haiku ("The shell" above) | both |
| 2) Allow remote access (SSH) | none | the menu |
| 3) Reboot, 4) Power off | only on Done (`restart_argv`, `power_off_argv`) | the menu |
| Linux 5) Back up this PC to this stick (`bko-stick-backup`) | none | the menu, and the GRUB entries as before |
| Linux 6) Restore this PC (`bko-stick-restore --any-disk`: a stick backup, on the stick or another disk) | none (its restore is bko-holt's, from a repository) | the menu, and the GRUB entries as before |
| The boot's own run (`bko.stick-backup`, `bko.restore`, `bko.stick-restore`) on the primary console, once per boot, and its result screen | none | the launcher runs it first, before bko-rescue, as the menu did; its result screen's "menu" is the menu, then Enter starts bko-rescue |

The menu comes up, its last line saying where Enter alone goes:

- from bko-rescue's shell, as `menu` (or `$BKO_MENU`): Enter goes back
  there, and `exit` in the shell back to bko-rescue's screen;
- when bko-rescue ends with 0 (Leave bko-rescue, or the terminal hung up):
  Enter starts it again;
- after three failures in a row (bko-rescue ending non-zero, however long
  it ran: one that fails on a key press long after its start counts too),
  with the last status: Enter starts it again, and one more failure brings
  the menu back.  An end with 0 resets the count.  So a shell stays
  reachable whatever bko-rescue does;
- instead of bko-rescue, on a Linux console other than the primary one
  while the boot's run goes on there, or while a stick tool holds the stick
  lock, asked again before each start (Enter there starts bko-rescue only
  once the run has ended): the warning not to reboot is seen, and
  bko-rescue's look for backups doesn't mount the disks a restore erases;
- after the boot's own run (Linux), as its result screen's "menu" says;
- for good, as before RT13, on an image without bko-rescue.

**The first notes.**  Before a Linux console's first bko-rescue, what the
menu's status screen says and bko-rescue doesn't, when there is any: the
RAM line (run from RAM, or "leave it plugged in" after a toram boot short
of RAM, or low-RAM mode) and the remote-access note (SSH open with the
stick's keys), up for 8 s or until Enter.  Since 2026-12-28 the PC's
addresses are above that note, which says "at the address above"; when
there is none yet, the screen is drawn again if one comes within the 8
s.  Since the `plymouth` branch's PL7 (2026-12-20; plymouth.md, "Failure
visibility", OQ12) also the failed-units line, "Boot problems: N failed
units (tty2: systemctl --failed)" ("1 failed unit" for one), when
`systemctl --failed` lists any: a quiet splash boot's messages were
under the splash.  That line alone is enough to show the notes, and the
menu's status screen shows it too, since the notes' prompt says that
"menu" in bko-rescue's shell shows them again.

**Two consoles, two scans.**  Each Linux console's bko-rescue gets its own
folder for the mounts of its look for backups: the console exports
`BKO_STORE_BASE=/run/bko-store/<tty>` (`ttyS0`, `tty1`; `pts/N` as
`pts-N`), bko-rescue passes it to `bko-store scan` and `release` as
`--base` (only a folder of its own in `/run/bko-store`), and the scan
reads no mount another scan made under `/run/bko-store` (that one's
release may take it away at any time): it mounts that filesystem again
(read-only, the same superblock) in its own folder.  So one console's
release no longer unmounts the store the other kept, and two scans at boot
don't rmdir each other's mount points.  bko-stick-backup's
`release_store_mounts` still unmounts any of them on partition 4 before
its own mount.  Still open: an idle bko-rescue on the other console keeps
the stores it found mounted read-only until its disks are planned, so a
restore on this console to a disk holding one says it is in use.

**A job that won't die.**  bko-rescue's jobs had time limits (`bko-holt
--version` and `stick` 60 s, `bko-store scan` 120 s), but after SIGKILL it
waited for the child with no limit, and a child in uninterruptible sleep
(a mount or read on a failing disk) never ends: the progress screen, which
takes no key, stayed for good on both consoles.  Now it waits 5 s
(`sys.rs`, `reap`), leaves the child behind, and the timed-out job's
problem screen (with its shell key) comes up.

**The dry run's entry (D14).**  `make-img.sh` writes "BackOtter rescue (dry
run)" (`other>bko-rescue-dry-run`, `bko.dry-run` on its line) under Other
Options..., after the serial and RAM entries; the Linux console runs
`bko-rescue --dry-run` on every console of a boot whose command line has
`bko.dry-run`.  It isn't one of `boot.env`'s harmless defaults (that list
is `holt/src/stick/boot.rs`'s; adding it is a holt change, left out).
boot-test.py's new `menu-dry-run` check (and `test_arm64_image.py`'s menu
specs) want it there, titled so, and `bko.dry-run` on no other entry.
Elsewhere `bko-rescue --dry-run` is typed in its shell.  On a dry run's
boot the menu shows items 5 and 6 but won't start them (they write the
stick or erase disks), and says so.  menu-dry-run doesn't want the entry
on an image from before RT13 (`dry_run_gate`: the serial line shows the
old console's status line and no bko-rescue first screen), so today's
images still pass boot-test (D7).

**The test hooks (D7).**  boot-test.py's `MENU` matches the old prompt
(`OLD_MENU`), bko-rescue's first screen (`RESCUE_FIRST`: its key line, the
only one that ends `s: shell | ... | L: lines | C: colour | P: plain`,
written as one run in one attribute) and plain mode's first question
(`PLAIN_FIRST`).  `Console.expect` takes a first screen on to the old menu
itself (`Console.to_menu`: `s`, after a Tab when no list has the focus, so
a text field doesn't take the `s`; then `exec $BKO_MENU` at the shell's
prompt), so every caller sees the old menu as before and types `1`: an
image from before RT13 works unchanged.  img-boot.py, key-login-test.py
and ro-boot-zoo.py take `MENU` and the `Console` from boot-test.py;
spike.py's `SerialLine` and stick-backup-qemu.py's `VM` do the same with
their own `to_menu`, and so does bko-realworld-1a's QEMU test
(`rw1a-qemu.py`'s `to_shell`).  At the BSD menu's Shell the harnesses go on
to the system's sh first (`TO_SH`, "The shell" above).  RescueGrind's L1
types on the screen, not the serial line: its `keyboard-shell` check types the keys `shell_keys`
picks from what the console shows (the serial line's first screen, or on
Linux the screen itself, `/dev/vcs1` by SSH): the old menu's `1`, else
bko-rescue's `s` (after a Tab off a text field), and the marker's `echo`
in that shell.  The wait after agetty's autologin is 90 s (was 20):
bko-rescue asks bko-holt about the stick before its first screen.

**Was it bko-rescue? (`console-rescue`, 2026-12-23).**  The old menu is
also what the launcher falls back to, and the harnesses drive it the same
way, so an image whose bko-rescue never comes up passed every other check.
`console-rescue`, a host check of every boot-test.py boot on every
platform, FAILs when the serial line never had bko-rescue's first screen or
plain mode's first question, whatever bko-rescue's exit status was.  The
status line above the menu tells the image: "BackOtter rescue stick
(placeholder console) on HOST" is the console from before RT13, which isn't
checked (a note says so); "BackOtter rescue stick: the menu, on HOST" is
the launcher; neither on the line is a FAIL, can't tell.
`--default-restore`'s boot isn't checked either (a note): its own restore
comes first.  img-boot.py starts no sshd at a menu that fails the check, so
a `+img` run FAILs at "rescuer boots", and `rescuer-serial.log.vm-run` says
why.  key-login-test.py has the check in both its cases.

**Tests.**  `testvm/test2/tests/test_console_launcher.py` (no
host): each console sourced with `BKO_CONSOLE_LIB=1` and driven with
stubs (the loop and its fallback, the slow failure, the end with 0, no
bko-rescue, `--menu`, getty's arguments, the dry run, the boot's run first,
the busy menu, the menu's Enter, the size, `stty -a` for illumos, TERM, the
fonts, the `$ENV` file in every sh here, interactive and not); then, where a
bko-rescue is built, the real one with the fake bko-holt on a pty, through
boot-test.py's `Console`: its first screen (a Machine list, a Type a
location), the menu, a shell from it and back, Enter back to bko-rescue.
test_holt_img.py drives img-boot.py through a scripted first screen.
`test_console_rescue.py`: `console-rescue` on what the three consoles print
over a bko-rescue that fails, ends with 0 or isn't there, and through
boot-test.py, img-boot.py and key-login-test.py on fake guests.

**On the images** (2026-12-19, without a rebuild): the 2026-12-17 `--test`
images of all seven platforms (2dd7d12, with bko-rescue as a tool) booted
under BIOS on clementi (and chopin), the old menu's shell given the new
console in /tmp and `exec`ed: on every platform bko-rescue's first screen
came up on the serial line, `to_menu` reached the menu, the menu's shell
and back, Enter back to bko-rescue, `menu` in bko-rescue's shell and back,
`exit` back to its screen, and the line said 24x80.  Two defects were
found and fixed there: NetBSD's sh reading `$ENV` for a script (the menu
failed with a syntax error), and illumos' line staying 0x0 (its xpg4 awk
took the field "0" for an empty string).  Not tried on the images: the
screen consoles (fonts), the quick-failure fallback, the dry-run entry and
the Linux boot runs; a boot-test of a rebuilt image is the next round's.

**On real boots** (2026-12-19, still without a rebuild): the same images,
each behind a throwaway overlay, booted in QEMU under BIOS and under UEFI
(boot-test.py's firmware, OVMF), the new console (and Haiku's
`on-serial.py`, illumos' `on-tty`) written from the old menu's shell to its
own path, and started as the image starts it: a reboot where the root keeps
it (FreeBSD, NetBSD, OpenBSD, DragonFly, their root remounted read-write in
the overlay; Haiku's BFS), else the gettys or SMF instances restarted
(Linux's overlay root, illumos' boot archive in RAM).  On every platform
the serial line showed bko-rescue's first screen (no old menu before it),
`L` and `C` redrew it, its shell said 24x80, `menu` and back, the menu's
shell and back, Enter back to bko-rescue's shell; a bko-rescue swapped for
one that exits 7 at once brought the menu up after three quick failures
("Enter: start bko-rescue again"), one more failure brought it back, and
the real one came back with Enter; boot-test.py's `MENU` and `to_menu`
took the first screen to the menu.  Linux also: `bko.dry-run` on the
command line (a bind mount over `/proc/cmdline`) gave the DRY RUN banner
and `bko-rescue --dry-run`.  The screen (QEMU's screendump and sendkey):
bko-rescue's first screen on every platform, centred on a bigger console,
and its shell, `menu` and back there (Haiku's Terminal window only seen,
not typed in: it doesn't have the focus).  Then a full boot-test.py of the
kept overlay (the injected image) passed for FreeBSD (BIOS and UEFI),
NetBSD, OpenBSD, DragonFly and Haiku (BIOS), and of every unchanged image
too (BIOS), Linux's failing
only `menu-dry-run`, as expected before the next round.  Two defects found
and fixed there: Linux's `set_font` read only the old kbd's
`showconsolefont -i` lines and so never changed the font (now 80x25 in
Terminus 32x16 on QEMU's 1280x800, BIOS and UEFI); FreeBSD's `pick_font`
divided by zero, as FreeBSD's sh expands every word of `a=X b=${a}`
before it assigns any (now `terminus-b32`, 80x25, under UEFI;
test_console_launcher.py checks the consoles for such lines).  On a
serial-console boot NetBSD's screen shows `ttyE1` (the root shell) and
BackOtter's console is on `ttyE0`, Ctrl-Alt-F1, as before RT13.

**The review's fixes, on a real boot** (2026-12-19, chopin, the 2026-12-17
Linux `--test` image behind boot-test.py's overlay, BIOS, with a small ext4
holding a store as a second disk): the new console and bko-store put in
the RAM root over SSH and the gettys restarted: the remote-access note
came first, then bko-rescue's first screen 8 s later; each console's
bko-rescue had its own `BKO_STORE_BASE` (`/run/bko-store/tty1`,
`/run/bko-store/ttyS0`); two scans with those bases mounted the store
disk in each folder beside the image's own scan's mount, and tty1's
release left ttyS0's; L1's `VCS_TEXT` read tty1's first screen and
`shell_keys` gave `s`; on `bko.dry-run` (a bind mount over
`/proc/cmdline`) the menu refused 5; a bko-rescue that failed after 12 s
brought the menu after three ends, and Enter brought the real one back.
Then a full boot-test.py of the unchanged image passed, `menu-dry-run`
"not wanted: the console is from before RT13".  Not booted: an image
built with the changed bko-rescue (its `--base` and the bounded wait are
covered by its unit tests), rw1a-qemu.py, RescueGrind's L1.

**Left for the user.**

- **Merge order**, as "Required on every image" says for that change:
  boot-test.py, the three consoles and make-img.sh are tests-digest and
  image inputs, so every ImgTest2 cell is due from the merge, and
  ImgTest2 cells re-key.  (`menu-dry-run` no longer FAILs an image built
  before RT13: see "The dry run's entry".)  Merge before an image round,
  and tell running loops.
- **Both consoles run a bko-rescue.**  On Linux tty1 and the serial
  console each start their own (as they each had a menu), and so does each
  console on the others: two sessions on one machine, each with its own
  scan of the disks (read-only, no replay) into its own folder (see "Two
  consoles, two scans").  Whether the second should wait (a lock, or
  "bko-rescue runs on tty1") is bko-rescue's to decide.
- **The menu from the first screen.**  It is a word in bko-rescue's shell;
  a key on the first screen (`m: menu`) would be a bko-rescue change, and
  its key line is the tests' pattern (`RESCUE_FIRST` allows keys between
  `s: shell` and `L: lines`).
- `gate_judge.py` and `bincheck.sh` still say "optional until RT13"; their
  rewording re-keys every gate layer, so it waits for the user's call (as
  does making their SKIP of a host without a rescue-bin a FAIL).  They check
  a host's sets; an image's own bko-rescue is ImgTest2's to hold ("The
  +rescue cells").

## What RT14 built

Built 2026-12-19 on the branch `bko-rescue`, on top of RT13, and run from a
copy on Chopin.  HoltTest1 `HT_VARIANT=rescue` (testvm/holttest1d/README.md,
"bko-rescue on the serial console") is an `+img` run whose rebuild is
bko-rescue's, answered over the image's serial console as a person would;
source, backup and verify are HoltTest1's own (fsmeta, the boot, health,
judge.py's dumps).

**The pieces.**

- `testvm/holttest1d/config-part.py` writes the source's `system.json`
  (stick-config.md's document: its dump as the layout, the backup's hostname
  and repository ID, the repository where the image sees it, a typed
  password) and its `.sha256` into `backotter/machines/ID/` on the image's
  BACKOTTER partition (GPT on Linux, the MBR's slice on the BSDs), in the
  run's throwaway overlay: mtools on a copy of the partition, then only the
  64 KiB chunks that changed written into the overlay with `qemu-io write
  -s`, and read back through the overlay.  The pin is never written; an
  overlay that already holds writes there is refused.  (add-ssh-key.sh's way,
  a loop mount of the raw image, would write the pin.)
- img-boot.py's relay (`IMG_BOOT_RELAY`, a `t2-only: rescue` block): a Unix
  socket in R; while a client holds it, the console's bytes go both ways
  (and still into the log), and img-boot.py answers no menu.
- `testvm/holttest1d/rescue-drive.py` is the person: from img-boot.py's
  shell to bko-rescue's first screen (Linux: the serial getty restarted;
  elsewhere: out of the old menu, which BKO_MENU returns from), then
  `bko-rescue --version` and `--profile` in bko-rescue's own shell, then the
  machine, the password, the newest backup, each old disk onto its target,
  Review (the typed serials, the confirmations), Restore, Done.  Plain mode
  answers the numbered questions; `HT_RESCUE_UI=full` holds every byte after
  the first screen to `testvm/rescue/screen.py` and the profile (a sequence
  the console's rule doesn't allow is a FAIL), and the Done box must draw
  whole, its Restart, Shell and Power off there.  A chooser with nothing to
  offer stops it with the Not offered lines as its why.
- ht1.sh and ht1-bsd.sh (`t2-only: rescue` blocks, which key no other cell)
  put this copy's launcher on the image (Linux: in place, the run's sshd moved
  into a scope of its own first, as the getty's restart would take it; the
  BSDs: the root remounted read-write and a reboot into it, img-boot.py's
  sshd started again from the menu), run the driver, then check `load --only
  status` (partition, format, close done; nothing next) and the decoy.  No
  refusals, dry run or stages of their own: bko-rescue's one `load --through
  close` is the rebuild.  No ledger row then; a plain run writes one since
  2026-12-23 ("The +rescue cells").
- `testvm/test2/tests/test_rescue_drive.py`: the driver's three flows against
  app-test's fake bko-holt (full screen on vt220 and on xterm, plain), the
  secrets, the serial reader's raw-then-screen switch, config-part.py's
  GPT and MBR parsing and its document, the relay.

**The images are older than the branch.**  Every pin on the farm is
2026-12-17's round (2dd7d12): its bko-rescue says 0.1.0 and is 8 rescue
commits behind this branch, and its console is the old menu.  The runs put
this branch's launcher on it (logs/rescue-image.txt has both hashes);
bko-rescue itself is the pin's (ht1.sh's `HT_RESCUE_BIN=FILE` can put a
newer one on Linux).

**What ran** (Chopin, 2026-12-19):

| Guest | UI | Result |
|---|---|---|
| debian13 (Linux, BIOS) | plain | PASS: restore, fsmeta 0 differences, boots, health, dumps agree (`rt14b`) |
| debian13 | full (vt220, ASCII, no colour) | PASS, the same (`rt14c`); again with the Done box check (`rt14e`) |
| freebsd15 (ZFS root) | plain | FAIL in bko-holt: machine, password, backup, then no disk offered (below; `rt14f`) |
| freebsd15 | full (vt100, ASCII, no colour) | the same screens held to screen.py, the same stop (`rt14j`; `rt14i` before it: zfs.ko's lines, below) |
| openbsd8 | plain | the same stop (`rt14h`) |
| netbsd11 | plain | the same stop (`rt14m`; `rt14k` before it: the decoy test, below) |
| dragonfly6 | plain | the same stop (`rt14o`; `rt14l` and `rt14n` before it: the typing rate and the plain head, below) |
| debian13, after the review (2026-12-20) | plain, the pin's bko-rescue | PASS, the same (`rt14r`) |
| debian13, after the review | full, this branch's bko-rescue (`HT_RESCUE_BIN`, ca63e24065ab) | PASS, the same (`rt14t`; `rt14s` before it: the Done race, below) |
| freebsd15, after the review (2026-12-20; this branch's bko-rescue and bko-holt put on the image, `HT_RESCUE_BIN` and `HT_RESCUE_HOLT`, built natively from the `rt14-wt` copy just after f4191baf, FreeBSD's bko-holt again from it 63 s before 477afb75 was committed: "Provenance", below) | plain | PASS: restore, mtree, boots, health, dumps agree (`rt14z`, Chopin; `rt14x` before it: the status check, below) |
| freebsd15 | full (vt100, ASCII, no colour) | PASS, the same (`rt14z`; `rt14v` before it: the ashift sysctl's warning, below; `rt14x`: the status check) |
| openbsd8 | plain | PASS (`rt14x`, Cage; `rt14v` before it: Review's choices, below) |
| openbsd8 | full | PASS (`rt14w`, Copland; `rt14v` before it: the Which backup? race, below) |
| netbsd11 | plain | PASS (`rt14x`, Chopin; `rt14v` before it: Review's choices) |
| netbsd11 | full | PASS (`rt14y`, Chopin; `rt14v`: the Which backup? race; `rt14w`: the zfs module's line, below) |
| dragonfly6 | plain | PASS (`rt14w`, Clementi) |
| dragonfly6 | full | PASS (`rt14w`, Czerny) |
| omnios60 (illumos, ZFS root, two inactive boot environments; this branch's bko-rescue and bko-holt built natively from the copy after 17cda837, put on the image) | plain | PASS: restore, mtree (the boot environments too), boots, health, dumps agree (`rt15i`, Chopin; before it `rt15a`, `rt15c`, `rt15e`, `rt15g`: below) |
| omnios60 | full (vt100, ASCII, no colour) | PASS, the same (`rt15j`, Chopin; `rt15d`, `rt15f`, `rt15h` before it) |
| haiku6 (Haiku, BFS; the same) | plain | FAIL in bko-holt's load: machine, password, backup, Disks, Review, Restore, then Make filesystems failed (below; `rt15b`, Chopin, and again `rt15k` with the final harness; `rt15a` before it: bash's bracketed paste) |
| haiku6 | full (vt100, ASCII, no colour) | the same stop at Make filesystems, every screen before it within the profile (`rt15c`, Chopin) |
| freebsd15, netbsd11, openbsd8, dragonfly6, omnios60, after the second review (2026-12-20; the committed harness, 7f8f0462; the same binaries) | plain and full | PASS, each the same as before (`rt16a`: Cinqcent, Chopin, Cage, Copland, Clementi, Czerny; below) |
| haiku6, the same | plain | the same stop at Make filesystems (`rt16a`, Chopin); full not run again |
| haiku6, after the fixes of "Haiku: the restart after partitioning" (2026-12-20; this branch's bko-holt 110440c9a434 and bko-rescue 48bbd27124fb, built from the copy, put on the image) | plain | PASS: Review, Restore, Restart to go on after partitioning, Restart pressed, then after the restart the same machine, backup and disks, Resume's Go on, Done; the backup's disk scsi_2_3_0 refused ("holds the backup being restored") on both passes; mtree (the boot stage's 5 lines), boots by itself, health, 0 dump differences (`rt17f`, Chopin; `rt17a`-`rt17e` before it, below) |
| haiku6, the same | full (vt100, ASCII, no colour) | PASS, the same (`rt17f`, Chopin) |
| haiku6, after the review of 602cbef6 (2026-12-20; the copy at e83e39e6, its bko-holt 86566aa14ac6 and bko-rescue c62e271aaff8 built natively from it on Chopin, put on the image) | plain | PASS: Restart to go on after partitioning (bko-holt's restart mark: `restart_needed` before format, "carries on from Make filesystems"), Restart, the disks under the same names after it, the mark and records read back, Resume's Go on (Review: "Nothing is erased: the restore goes on from Make filesystems"), format to close and nothing of partition's in bko-holt's log after the restart, Done; the backup's disk scsi_2_3_0 refused; mtree (the boot stage's 5 lines), boots by itself, boot state, health, 0 dump differences (`rt18a`, Chopin; kept in /bkoscratch/holttest1d/rt18a) |
| haiku6, the same | full (vt100, ASCII, no colour) | PASS, the same (`rt18a`, Chopin) |
| haiku6, after the review of e83e39e6 (2026-12-20; the copy at 6e19efaa, its bko-holt a3c49bab4706 built natively from it on Chopin, bko-rescue c62e271aaff8 as `rt18a`'s (rescue/ unchanged), put on the image) | plain | PASS: Restart to go on after partitioning, Restart, Resume's Go on after the restart (format, mount, restore, boot, close in the resumed log, each stage after format ours by `format.began`'s boot), Done; the backup's disk scsi_2_3_0 refused; mtree (the boot stage's 5 lines), boots by itself, boot state, health, 0 dump differences (`rt19a`, Chopin; kept in /bkoscratch/holttest1d/rt19a) |
| haiku6, the same | full (vt100, ASCII, no colour) | PASS, the same (`rt19a`, Chopin) |
| haiku6, the boot by its identity (2026-12-20, "Haiku: the boot's identity"; bko-holt 2c1c78f22083 built natively from the copy on Chopin, bko-rescue c62e271aaff8 as `rt19a`'s, put on the image) | plain | PASS: Restart to go on after partitioning (the restart mark's `boot_id`), Restart, Resume's Go on after the restart, Done; the backup's disk scsi_2_3_0 refused; mtree (the boot stage's 5 lines), boots by itself, boot state, health, 0 dump differences (`rt20a`, Chopin; kept in /bkoscratch/holttest1d/rt20a) |
| haiku6, the same | full (vt100, ASCII, no colour) | PASS, the same (`rt20a`, Chopin) |
| haiku6, after the review of 440d50a1 (2026-12-20, "Haiku: the boot's identity, after the review of 440d50a1"; bko-holt ce67b1afb2d5 and bko-rescue d240adf4fa68 built natively from the copy on Cinqcent, put on the image) | plain | PASS: Restart to go on after partitioning (the restart mark's `boot_id` and, for an older bko-holt, `boot SECS`), Restart, Resume's Go on after the restart, Done; the backup's disk scsi_2_3_0 refused; mtree (the boot stage's 5 lines), boots by itself, boot state, health, 0 dump differences (`rt21a`, Cinqcent; kept in /bkoscratch/holttest1d/rt21a) |
| haiku6, the same | full (vt100, ASCII, no colour) | PASS, the same (`rt21a`, Cinqcent) |

**Found.**

- *bko-holt, fixed after the review (holt/src, 2026-12-20; ac3f201d and
  3516540a, reviewed after, below):* on FreeBSD (and every system
  `other/load.rs` scans: NetBSD, OpenBSD, DragonFly, illumos), `plan --json`
  without `--map` refuses every disk as `backup_drive` ("holds the backup
  being restored") when the local repository is on any mount but `/`.
  `holds()` (load/target.rs, the `t.b.devno == m.devno` test) compares
  device numbers that the BSD scan never fills in (`Mount::default()`, an
  empty `devno`, and the same on each disk), so every disk "holds" the
  repository's mount.  Load with `--map` doesn't ask, which is why HoltTest1
  `+img` never saw it; bko-rescue lists candidates from the plan, so with a
  backup on a USB disk it can restore nothing on the BSDs.  Fixed: an empty
  devno never matches, so only the names do there (the disk whose partition
  the mount names still holds it); Linux's numbers are never empty, so
  nothing changes there (`an_empty_device_number_holds_nothing`).  The BSD
  runs pass the chooser with it put on the image (below).
  Its review found the names too few: a repository on what's stacked on
  the USB disk (OpenBSD softraid, NetBSD cgd or RAIDframe, FreeBSD ZFS on a
  GPT or disk-id label, DragonFly's /dev/serno/ link) named no disk, so
  that disk was offered.  Fixed: the BSD scan reads what's stacked
  (`bioctl softraid0`, `cgdconfig -l`, `raidctl -s`, `kern.geom.conftxt`,
  the pools' `zpool status -P` paths, devfs links), counts such a mount as
  the disk's (in use), and records its mount points on the disk
  (`TargetDisk::mounted`), so the backup's disk is `backup_drive` there as
  on Linux, not `in_use`.  Refusals only; Linux's scan is unchanged
  (other/load.rs tests: softraid, cgd and RAIDframe, a gpt-label pool,
  serno).
- *Console, fixed after the review:* a boot run whose console script died
  before it wrote `ended` kept every other console on "menu busy" for good;
  the script now leaves its pid in the mark, and a dead one ends the wait
  (`boot_run_going`).
- *Image, for the user (stick/freebsd):* the FreeBSD image doesn't preload
  zfs.ko, so the first ZFS command (bko-holt's plan, at Disks) loads it and
  the kernel prints `ZFS filesystem version: 5` and the pool version on its
  console, the serial line, over bko-rescue's full screen (`rt14i`: the
  interpreter's fault, the last cell written).  bko-rescue's 60 s repaint
  mends it for a person; preloading it (`zfs_load="YES"`) would keep it off.
  The harness loads it before driving, and says so, and when the image
  hadn't loaded it the ok line carries it as a known finding: a full-mode
  PASS on freebsd15 doesn't show what the image's console looks like.
- *bko-holt, minor:* on NetBSD the plan lists the rescuer guest's disk (24
  GiB to the kernel, grown by `qemu-img resize`) as 17.2 GB, the size its
  stale disklabel records, not the drive's.
- *Harness, fixed:* the serial getty's restart killed img-boot.py's sshd (it
  was in the getty's unit); BSD's `sshk` takes its script on stdin, so the
  launcher goes by `put`; the decoy check told an unanswered ssh from a
  lost filesystem, and on the BSDs reads the label with tr(1), not
  strings(1) (NetBSD's image failed the strings test, `rt14k`; tr passed, `rt14m`); the Done box was read at its title, before its body; a run
  whose bko-rescue didn't reach Done skips verify (it would boot an empty
  disk); on DragonFly the driver types at boot-test.py's 960 bytes a second,
  as its sio drops faster input (`rt14l` lost the end of the profile line);
  `testvm/rescue/drive.py` finds plain mode's head when it comes split
  across reads, as a 9600-baud line gives it (`rt14n`: the screen got its
  `\r`).
- *The review's fixes (2026-12-20):* on Linux the decoy's blkid exit comes
  back beside its output, so a decoy wiped (blkid's 2) is a FAIL and only an
  unanswered ssh a HARNESS (as the BSDs' reachability test first); the
  driver puts each `--map` pair on the old disk whose row names its source
  (`by_row`: by position only where rows show models; a row count other
  than the map's, a disk the map leaves out, stops it); ht1.sh refuses at
  the start what the variant isn't built for (UEFI, arm64, `HT_FIT`,
  `HT_REFORMAT`, `HT_POOLS` and truenas mirror's own, `HT_THROUGH`,
  `HT_RESUME`, `HT_QUICK`), never runs with them dropped; every file put on
  a Linux image is checked by its sha256 before the rename, as on the BSDs;
  the ok and FAIL lines name the bko-rescue driven (its version, which has
  no commit, its sha256's head, the pin's or `HT_RESCUE_BIN`'s).  The first
  run with this branch's bko-rescue (`HT_RESCUE_BIN`, `rt14s`) stopped at
  Done on a harness race: the keys line's head came in one read and the
  blanks over Restoring's longer line in the next, and the driver looked
  for Cancel between them; it now reads the redraw to its end first.

- *The BSD runs after the review (2026-12-20):* one guest each of FreeBSD,
  OpenBSD, NetBSD and DragonFly, plain and full, all PASS, with this
  branch's bko-rescue and bko-holt put on the pin's image (ht1-bsd.sh's
  `HT_RESCUE_BIN` and `HT_RESCUE_HOLT`; no image built, no bin refreshed).
  On the way:
  - *bko-holt, fixed (477afb75):* on FreeBSD 15 the pool's create set the
    least ashift by `vfs.zfs.min_auto_ashift`, whose every use prints
    "WARNING: sysctl vfs.zfs.min_auto_ashift is deprecated" on the kernel's
    console, over bko-rescue's full screen (`rt14v`: screen.py's fault at
    Make filesystems).  It sets `vfs.zfs.vdev.min_auto_ashift` now, the old
    name only where that isn't; the same ashift, restore output unchanged.
    Reviewed after (below).
  - *Image, for the user (stick/netbsd):* NetBSD's image doesn't preload
    the zfs module either, and bko-holt's plan loads it on a source with no
    pool too: "ZFS filesystem version: 5" in the screen's last cell
    (`rt14w`).  The harness loads it first, as on FreeBSD, and the ok line
    carries it as a known finding.
  - *bko-holt, minor:* after close has exported a pool, `load --only
    status` says format "not done (not made yet: zroot/...)" and assemble
    "missing: pool zroot" beside "next: nothing; every stage is done":
    status can't see an exported pool's datasets, and says not done rather
    than unknown.  The harness takes it as a note (`rt14x`).
  - *Harness, fixed:* a `${V:+...}` holding an apostrophe in ht1-bsd.sh's
    note line was a "bad substitution", which ends bash's phase loop with no
    FAIL said: `rt14u`'s eight runs said RESULT PASS with no rebuild and no
    verify.  ht1.sh and ht1-bsd.sh now count the run's phases.tsv rows, and
    a run short of them is a harness FAIL.  The driver read Which backup? at
    its title, before the list was drawn (`rt14v`, netbsd11 and openbsd8 at
    115200 baud); it waits for the list now, and reads Disks, the chooser's
    return and Review once the redraw has ended.  Plain Review has no
    `a) Advanced` where no reformat is possible (the BSDs): "Choose [r, c,
    b]" (`rt14v`).

- *illumos and Haiku (2026-12-20, Chopin):* ht1-bsd.sh's rescue blocks
  now take both.  Haiku's launcher is `stick/haiku/console` and
  `on-serial.py` under `/boot/system/non-packaged/lib/backotter`, its
  bko-rescue in `/boot/system/non-packaged/bin`, and the image reboots
  into them (its BFS root is writable).  illumos' root is the boot archive
  in RAM, so a reboot would lose the launcher: the run's sshd, which
  img-boot.py started from the serial console's shell and so in that SMF
  instance's contract, is started again under `ctrun` in a contract of its
  own (img-boot.py's own sshd line: the image has no `pargs`, `rt15c`),
  checked to be outside the instance's (`svcs -p`), and rescue-drive.py
  restarts `backotter/console:serial` from that shell, as Linux's getty.
  Each file put on the image is hashed by reading it back over SSH (the
  illumos image has no sha256 tool, `rt15a`).  On the way:
  - *bko-holt, for the user (Haiku; fixed 2026-12-20, "Haiku: the
    restart after partitioning", below):* `load --through close` can't restore
    Haiku in one go.  Its plan says, after partition, "Haiku publishes a new
    table's partitions only at boot: restart this system before the format
    stage", but the load goes on, and Make filesystems fails: "mkfs: Failed
    to get disk device for path /dev/disk/scsi/2/1/0/0: No such file or
    directory" (`rt15b` plain, `rt15c` full).  bko-rescue's Failure screen
    then offers Help, Try again, Shell, Report and Power off: no restart,
    and nothing tells the person one is needed.  HoltTest1's Haiku runs
    pass because the harness reboots between partition and format.  Not
    tried: a restart from bko-rescue's shell and Go on after it.  The fix
    is a design choice (bko-holt stopping after partition on Haiku with a
    "restart, then Go on" the screens can show, or bko-rescue running the
    stages itself there).
  - *bko-holt, for the user (Haiku; fixed 2026-12-20, below):* the disk holding the backup is offered
    as a target: Disks lists the rescuer's disk mounted at the repository
    (`scsi_2_3_0`) as "Not used ... befs Haiku", and the chooser offers it
    ("3) scsi_2_3_0, 25.8 GB, no serial: bigger").  `holds()` can't name it:
    Haiku's mounts come from df as `/dev/disk/scsi/2/3/0/0`, which
    `resolve_name` takes down to its last component, `0`, while the
    partition is named `scsi_2_3_0_0` (other/haiku.rs `part_name`).  illumos
    refuses it ("holds the backup being restored").  Refusals only; not
    fixed here (holt/src).
  - *bko-holt and bko-rescue, for the user (illumos):* the plan reports no
    serial for the virtio disks (illumos knows them: the harness names its
    disks by them) and the same model for each, so the chooser's rows for
    the target and the decoy, both 16 GiB, were the same, "Virtio Block
    Device, 17.2 GB, no serial" (`rt15e`).  Full screen tells them apart
    by the contents line under each row (blank, or the decoy's pool);
    plain mode's rows have none, so a person there couldn't tell which
    disk is erased, and Review's "type its size and name" is the same for
    both.  The harness now makes the illumos decoy 2 GiB bigger, and
    rescue-drive.py picks a target by its size (`--target-size`) where no
    row names it: a person's way when only sizes differ.
  - *Harness, fixed:* Haiku's /bin/sh is bash, whose bracketed paste sent
    `ESC [ ?2004l` after the driver's exit line from bko-rescue's shell,
    after `begin()`, which the profile doesn't allow (`rt15a`): the driver
    turns it off in that shell first.  A rescue run that stops before Done
    for the harness's own reasons now skips verify too, as one whose
    bko-rescue didn't reach Done.  The target sizes come from the source
    images (`rt15g`: `qemu-img info` on a target QEMU holds fails).

- *The second review (2026-12-20):* the BSD PASS runs above had used
  earlier, uncommitted harnesses (each run's `logs/manifest.txt` hashes the
  ht1-bsd.sh it ran: only freebsd15's `rt14z` ran 579c8465's), and no
  manifest said which rescue-drive.py ran.  Done after it:
  - *Reviews of the holt/src commits* (High, read through, the 2309-test
    holt suite run once after, 0 failed, cinqcent): 477afb75 (the ashift
    sysctl) has no correctness fault.  Its post step's `[ -z "$ak" ]` is
    dead on FreeBSD (FreeBSD never takes `under_hostid`, whose EXIT trap is
    what such a guard is for, and `ak` is always set before the create),
    and with neither sysctl there the create still fails with sysctl's own
    error, as before; left as they are (a change re-keys seven golden plans
    and needs FreeBSD's bko-holt built again, for no difference).
    3516540a (the backup's disk under what's stacked on it, 460 lines of
    other/load.rs) has none either: `TargetDisk::mounted` is filled only by
    the BSD scan and read only by `holds_mount`, for `backup_drive`; the
    stack walk (`Stacked::on`) can't loop (a seen list); a dataset of a
    pool the load itself owns lands in `mounted` too, but only an exact
    match with the repository's mount point refuses, so it refuses nothing
    a target needs.  Refusals only; restore output unchanged.
  - *Driver, fixed:* at the full-screen chooser the rows were read 0.5 s
    after its title, and a target row not drawn yet fell through to the
    size pick; with `--target-size` on every BSD and the decoy the target's
    size there, a lone decoy row would have been its one match (a FAIL at
    the decoy check, not a false PASS).  The chooser is read once its
    redraw has ended, a size pick (`full_pick`, `plain_pick`) is made only
    for a target that has a `--target-size`, and ht1-bsd.sh gives one on
    illumos alone, where the decoy is 2 GiB bigger.
  - *Harness:* a rescue run's `logs/manifest.txt` now hashes the
    variant's own inputs too (rescue-drive.py, config-part.py, img-boot.py,
    drive.py, screen.py, the launchers); the status check's exported-pool
    test is a function (`rescue_status_exported`) with cases in
    ht1-bsd-test.sh; test_rescue_drive.py checks `gb` against plan.rs's and
    demo.rs's own Rust test values, and the size pick, the chooser rows,
    Review's plain choice and Which backup?'s list.  Not unit-tested: the
    phases.tsv count guard (exercised by every run below, its failure path
    by none) and the illumos `ctrun`/`svcs` script.  The phase-count guard
    stays in the rescue blocks only: in a plain, img or other cell it would
    re-key that cell (a `t2-only` block keys only its variant).
  - *Provenance:* the build records name the copy (`src`
    ~/backotter-work/rt14-wt), not a commit.  bko-rescue for the four BSDs
    was built on Chopin at 00:36-00:38Z and their bko-holt on Cinqcent at
    00:39-00:41Z, after f4191baf (00:31Z); FreeBSD's bko-holt again at
    01:07:53Z, 63 s before 477afb75 was committed (01:08:56Z), from its
    tree; illumos' and Haiku's at 01:35-01:43Z, after 17cda837.  holt/ and
    rescue/ haven't changed since 477afb75, and Chopin's copy matched the
    branch head for them before it was refreshed; the build logs show
    build-holt's port lock, not the cmp-run.sh reservation.  The runs below
    use those same binaries (the sha256s in their ok lines).
  - *Again from the committed harness* (`rt16a`, from the copy at
    7f8f0462, its `COMMIT` in the manifest's tree line, ht1-bsd.sh
    56e4b30e1d61, rescue-drive.py ad24020d6834): RESULT PASS with 4
    phases.tsv rows, bko-rescue's PASS over the serial console, mtree,
    boots by itself, health and 0 dump differences for freebsd15 plain and
    full (Cinqcent; the zfs module and exported-pool notes as before),
    netbsd11 plain and full (Chopin; the zfs note), openbsd8 plain (Cage)
    and full (Copland), dragonfly6 plain (Clementi) and full (Czerny);
    omnios60 plain (Cinqcent) and full (Chopin) PASS the same, both inactive
    boot environments' mtree, the old one booted and judge.py bes too, the
    target picked by its size (`--target-size`); haiku6 plain stops at
    Make filesystems as `rt15k` did, its chooser passed by the disk's name
    (no `--target-size` there now).  haiku6 full wasn't run again.

**Haiku: the restart after partitioning (2026-12-20, the user's "Fix
both").**  Haiku publishes a new table's partitions only at boot.

- *bko-holt:* a writing run whose stages go past partition stops after
  partition's `stage_done` on Haiku: a `restart_needed` event (`stage`,
  `next`, `why`) and `end` with exit 6 (`EXIT_RESTART`; holt-json.md's exit
  table and events), and in text mode the same words on stderr.
  `--only partition` and a dry run don't stop.  Its partition records in
  `RUN_DIR` (`/var/run/bko-holt`, on Haiku the boot volume's
  `/boot/system/var/run`) last across the restart (`rt17d`: the record
  read back after it).  Haiku's MBRs carry no disk signature (0, which
  `TargetDisk::is_ours` takes for no identity), so after the restart Go
  on's plan refused the target as "not blank (a partition table); give
  --erase" (`rt17c`); on Haiku only, this session's record of the table
  load wrote, with that table on the disk, now makes the target the
  layout's (`recorded_ours`); elsewhere refusals are as before.
- *bko-rescue:* `judge` takes `restart_needed` with end 6 and exit 6, and
  nothing failed, as `End::Restart` (anything less is a Failure as
  before).  Its screen, "Restart to go on" (10c): the stages (Make
  partitions ticked), why (Haiku sees new partitions only after a restart;
  nothing has failed), and what to do (leave the stick in, Restart, then
  the same machine, backup and disks, and Go on carries on from Make
  filesystems); Restart (at once: the stick is meant to stay in), Shell,
  Power off.  The session's secret files are wiped first, as at any end
  (on Haiku bko-rescue's session is in RAM, `session_base`, so the restart
  loses them anyway; bko-holt's own `RUN_DIR` is the one on the boot
  volume).  Haiku's restart and power off are `shutdown -r -q` and
  `shutdown -q`, as the launcher's menu.
- *Go on after the wipe:* Go on runs its stages one by one, each built at
  Review with the session's secrets, so once boot's `keys_done` wiped
  them, close's run still named the password file and bko-holt refused it
  ("--password-file ...: isn't there", `rt17e`; on any platform, not only
  Haiku).  Before a run built before the wipe that carries a secret, the
  runs left are now made from a new plan with none, as Try again does
  (the same disks, else Disks; a key the plan still asks for, typed
  again).
- *Runs:* `rt17a` (the backup's disk still offered: df's wrapped line,
  `/tmp`'s link), `rt17b` (the driver read the launcher's reset after
  Restart), `rt17c` (Go on refused: "the target isn't blank"), `rt17d`
  (the records read after the restart), `rt17e` (close's run named the
  wiped password file), then `rt17f` plain and full PASS.
- *The backup's disk:* Haiku's mounts name a partition by its node,
  `/dev/disk/scsi/2/3/0/0`, which isn't a link, so `resolve_name` took it
  to its last component, `0`; on Haiku every `/dev/disk` node form now
  names the scan's disk or partition (`haiku::dev_name`: `scsi_2_3_0_0`,
  a raw node its disk, `virtual/virtio_block/...` and `ata/.../master`
  the same).  On the image that alone wasn't enough (`rt17a`'s df and plan,
  logs/rescue-plan.txt): `/tmp` there is a link to
  `/boot/system/cache/tmp`, df names the repository's volume by that path,
  too long for df's 17-character column, so it wraps (a padding line
  before its type's line) and load's scan read no mount at all.  The scan
  now reads df's wrapped lines (`parse_df_wrapped`; the report keeps
  `parse_df`'s reading, as a change there would change the layout a backup
  records: for the user), and on Haiku the repository's mount is found by
  its real path too.  Refusals only; Linux's and the BSDs' paths go as
  before.
- *Harness:* rescue-drive.py answers Restart to go on by pressing Restart
  (sent, not read back: the launcher's reset after it is no screen of
  bko-rescue's, `rt17b`) and exits 3; ht1-bsd.sh then waits for the
  restart, readies the disks and the repository again, saves status and
  the records (logs/rescue-status-restarted.txt), and runs the driver
  again with `--resume`, which requires Resume's Go on and goes on to
  Done (the first pass in logs/rescue-1).  `--backup-disk` (the last
  disk's name; not on illumos, whose rows show models) requires a "Not
  offered: NAME ...: holds the backup being restored" line and fails a
  chooser that offers it.

**After the review of 602cbef6 (2026-12-20).**  Ten findings; what changed:

- *The restart, by what the system can see, not the run's shape (found
  high):* the stop after partition fired only in a `--through` run that
  ran partition, so bko-rescue's Start again (`--only partition`, then
  `--through close`, partition skipped as done), Try again and Go on
  (`--only STAGE`) reached Make filesystems unrestarted.  Now a committed
  partition stage on Haiku writes a restart mark, `RUN_DIR/partitioned.boot`
  (`status::restart_marker`: the layout and targets, `boot SECS`, when this
  boot began, by `sys::boot_time`; since "Haiku: the boot's identity",
  below, `boot_id ID`, and at the stage's end `heads TGT SHA`),
  as it begins and again at its end; any later stage of a committed run is
  refused while the mark names this boot (within 5 s), whatever the run:
  `restart_needed` (`next` the stage it would have run) and exit 6.
  `--only partition` still ends 0 (HoltTest1's Haiku stages restart after
  it, as before).  bko-rescue: Restart to go on names that stage
  (`End::Restart { next }`, no fixed Make filesystems); fixture
  `app-rec-goon-restart` (Go on's `--only assemble` refused for the
  restart).
- *recorded_ours (found high and medium):* a record (node and size only:
  Haiku's scan gives no serial) and the layout's table were enough, so a
  restart that brought the source's own disk up under the target's node
  would have been formatted without --erase.  The reviewer's fix (no
  signatures, as `as_partition_left_it`) would refuse every Go on after
  format (BFS has no UUID) and every target whose old partitions survive
  Haiku's partition stage, which zeroes nothing.  Instead the target must
  still begin as the partition stage left it: the restart mark's heads
  (SHA-256 of each recorded partition's first 64 KiB, read from the raw
  node) match now; or a format stage of this layout onto it has begun
  since (`RUN_DIR/format.began`, written as a committed format stage begins
  on Haiku, removed by a partition stage).  Both marks are the latest
  partition stage's (it rewrites them), which ties a record to that
  stage, not to months-old leftovers of another; the docs no longer call
  Haiku's records "this session's".  Left: a disk renamed onto the target's
  node by a second reboot after format, holding a copy of the same
  layout, is not told apart; a target whose old BFS Haiku mounts at boot
  is refused after the restart (heads changed, or held), not formatted.
- *The backup's disk on every node form (found medium):* `dev_name` names
  a logical partition's node (0_1, 1_0) or one after an empty slot as no
  scanned partition (the scan named partitions by the table's numbers then;
  since QA 28 by Haiku's own).
  `holds` on Haiku now also takes any node in the disk's own directory
  (`haiku_node_of`), with tests for 1_0, 0_1 and a gap; the scan's own
  `mounted` already matched them by its name prefix.  `dev_name`'s comment
  says what it is.
- *df's wrapped lines (found low):* load's scan sees every mount point
  past 17 characters on Haiku now, the backup's and load's own under
  --target (`/mnt/bko-target/boot/efi`), for every stage: documented at
  `parse_df_wrapped`; nothing it writes changes.
- *Harness (found medium):* after the restart ht1-bsd.sh refuses to go on
  when the disks came up under other names (the driver's `--map` and
  `--backup-disk` were worked out before), and fails a resumed pass whose
  part of bko-holt's log partitions or erases (`logs/rescue-load-resumed.log`);
  rescue-drive.py's resumed pass requires Go on's Review (nothing erased,
  not from Make partitions; test in test_rescue_drive.py).  The post-restart
  Go on in bko-rescue is `app-rec-goon`'s flow (Go on from assemble, each
  stage alone, no --erase); the Haiku-only parts (the restart mark,
  `recorded_ours`) are bko-holt's unit tests.
- *Evidence (found medium):* `rt17a`-`rt17f` were deleted from Chopin by
  the earlier cleanup (checked 2026-12-20: no `rt17*` there), so rt17f's
  claims had no logs; `rt18a` (the table above, plain and full PASS with
  these fixes) replaces them, and its run directories are kept.
- *Not changed:* `replan_after_wipe` applies on every platform (the bug,
  close's run naming the wiped password file, is any platform's), covered
  by `app-rec-wiped-keys` (Linux's fixture); no farm Go on run on Linux,
  the BSDs or illumos was made.  Restore output: nothing here writes into a
  restored tree or changes a command's bytes; the marks are in `RUN_DIR`.

**After the review of e83e39e6 (2026-12-20).**  One finding (high):
`recorded_ours` took `format.began` (the layout and the pair, nothing of
the disk) as enough for every run after format began, across boots.  A
format, mount or restore that failed or stopped, a restart, and another
disk of the size with the layout's table under the target's node (the
source's own, its data) would have been ours: Go on's `--only format`
would have run `mkfs -t bfs` on it without --erase, or mount and restore
written into it.  Now (6e19efaa) `format.began` carries the boot it began
in (`boot SECS`, as the restart mark), and once format's read-back shows
it done, a `heads TGT SHA` line per target (what format made,
`partition_heads`).  `recorded_ours` takes it only while it names this
boot (no restart since, so the node is still that disk: Go on's later
stages and Try again in the same boot), or while the target begins with
format's end heads (a restart before anything else wrote there); else, as
before, the restart mark's heads (a format that wrote nothing yet).  After
a restart past those (a format that didn't end, a mount's or restore's
writes) nothing on the target tells it from another disk with the
layout's table, so it is refused without --erase: Start again, not Go on.
This also closes the 602cbef6 review's "Left:" case (a disk renamed onto
the target's node by a second reboot after format).  Unit tests: the
finding's case refused, ours in format's boot, ours after a restart by
format's end heads and not once they change, another layout's
`format.began` not ours; format.began's boot line as format begins, and no
heads after a format that didn't end.  haiku6 plain and full again with it
(`rt19a`, the table above): PASS.  Restore output: unchanged.

**Haiku: the boot's identity (2026-12-20, the user approved the fix).**
Which boot a mark or the lock was written in was the clock less Haiku's
system_time() (`sys::boot_time`), matched within 5 s.  A clock step of
more than 5 s within one boot (a time sync, the user's `date`) made it
look like a restart: format would run before Haiku had published the new
table, and mkfs could write at the old partitions' extents; a clock reset
to the same time at every boot (no RTC battery, a VM's fixed clock) made
every restart look like none, so the restore was refused for a restart
forever.  Now a boot is told by its identity (`sys::boot_id`, `BootId`):
16 bytes of the random source (`recovery::random_bytes`), 32 hex digits,
kept as the target of a symlink, `/.bko-holt-boot-id`, in Haiku's root.
That root is rootfs, in memory, made anew at every boot (the volumes are
mounted under it; checked on haiku6: `df /` says rootfs, its links dated
at the boot, and a symlink can be made there), so the link is gone after
any restart and nothing but a restart removes it.  The first caller in a
boot makes it (`symlink` makes it or fails if it is there, so of two at
once one makes it and the other reads that), every later one reads it; a
link there that names no identity is an error and is left alone.  Its
users: the restart mark and `format.began` carry `boot_id ID` in place of
`boot SECS` (`status::restart_mark_text`); `partitioned_this_boot` says
`ThisBoot::{Yes, No, CantTell}`; `format_began_this_boot` is true only for
this boot's identity; the lock line carries `"boot"` and a lock of another
boot is stale whatever its pid (`exec::holder_since`; the lock's mtime
against the clock's boot is gone).  Fail safe, for what an older
bko-holt left on the stick: a restart mark with no `boot_id` (`boot SECS`)
can't say whether a restart came since, so a committed stage after
partition writes nothing (`commit_refused`, exit 1, "run the partition
stage again (it erases the targets), restart, then go on"; the partition
stage itself still runs and writes the mark anew); an older
`format.began` names no boot, so `recorded_ours` goes by the heads alone,
as after a restart; a lock with no `boot` goes by its pid, as elsewhere.
Where the identity can't be had on Haiku (rootfs refusing the link, no
random source), a committed stage from partition on writes nothing
(`commit_refused`); a dry run is unchanged.  holt-json.md's exit 6 and
`commit_refused` rows say so.  Unit tests: `boot_id_made_once_then_read`
(made once and read back, a failing source, a foreign link or file left
alone, eight threads at once get one identity), the restart test's marks
by identity, an older mark refused for assemble in this boot and another
and the partition stage rewriting it, no identity refusing partition and
assemble (a dry run not), the lock by its boot, `recorded_ours` with an
older `format.began`; on Haiku itself `haiku_boot_id_kept_in_rootfs`.
On haiku6 (a kept build guest on Chopin, the copy's bko-holt built in it):
the link absent at first, then one identity for every call in the boot,
the same after the clock was set a day ahead and then back to 2017, and a
new one after `shutdown -r` (the link gone at boot, made anew).
`boot_id_made_once_then_read` passes there too (three of the Linux
fixtures' tests don't run on Haiku: its scan, a full disk; nothing of the
boot's).  RT14 again with this bko-holt (2c1c78f22083) and `rt19a`'s
bko-rescue (c62e271aaff8; rescue/ unchanged since) put on the image
(`rt20a`, the table above): plain and full PASS, the restart mark naming
its boot by `boot_id`.  Restore output: unchanged (the marks and the
lock are in `RUN_DIR`, the identity in rootfs).

**Haiku: the boot's identity, after the review of 440d50a1 (2026-12-20).**
Five findings (a sixth entry found nothing), all fixed but one sub-claim.  (1) A lock with no `"boot"`
(an older bko-holt's, or one written where the identity couldn't be had)
went by its pid alone on Haiku, where no start time tells a reused pid and
team ids come out much the same each boot: after a power-off mid-run every
run could be refused with `lock_held` until the file was removed by hand.
Now (`exec::holder_since`), where the lock's boot and this one can't be
compared and the clock's boot is known (Haiku's alone,
`sys::clock_boot_time`, the clock less system_time(), kept for this and
nothing that tells a boot), such a lock is stale when it names the run's
own pid (no lock is the run's yet: `holder` is asked only by a run that
holds none) or is older than the clock's boot (the older bko-holt's own
test, no worse than it was); else by its pid.  The finding's claim that
bko-rescue's Stop would signal that unrelated pid is wrong: `stop_load`
signals only the pid of the run it started, and only when the lock names
it.  (2) The fail-safe for an older restart mark was a dead end in the
TUI: Try again and Resume repeat the refusal, and Failure said to make a
report.  bko-holt's text now says that again won't change it and how to
go on from the shell (`--only partition --erase TARGET --commit`, restart,
then Resume), and bko-rescue's Failure for `commit_refused` says nothing
was written, that trying again is refused the same way, and that the way
on is the shell's when what happened says so, else a report
(`REFUSED_TODO`).  (3) An older bko-holt reads only `boot SECS`: the
restart mark and `format.began` carry it again beside `boot_id`
(`status::restart_mark_text`, from `Events::clock_boot`), which this
bko-holt never reads, so an older one in the same boot stops for the
restart as before.  (4) The link's folder is checked to be rootfs
(`sys::fs_name`, Haiku's `fs_stat_dev` and `fs_info.fsh_name`, read at
byte 456): a root that is a disk's volume would keep one identity for
every boot, so there the identity is an error (`commit_refused` from
partition on).  (5) A `boot_id` that is no identity (a torn or edited
mark) is `ThisBoot::CantTell`, not another boot's.  Unit tests:
`a_mark_names_its_boot_by_its_identity` (the legacy line beside the
identity, an older mark and torn ones can't tell), `fsh_name_read_from_fs_info`,
the lock's cases with a live child's pid and our own (`one_load_at_a_time`),
format.began with the legacy line (`haiku_stops_after_partition_for_a_restart`);
on Haiku `haiku_boot_id_kept_in_rootfs` also reads `/` as rootfs and
`/boot` as bfs.  RT14 haiku6 plain and full again with it (`rt21a`, the
table above): PASS.  Restore output: unchanged.

**Not done.**  GELI and softraid sources (bko-rescue's passphrases; the driver has `--passphrase-file`),
UEFI sources (bko-rescue's load writes NVRAM and verify boots a fresh one;
the run has to carry the NVRAM over or the load has to be told).  The BSD
and illumos runs' PASS is with this branch's binaries put on the 2026-12-17 images;
an image round with them is still to come.  UEFI sources and arm64 guests
are refused by ht1.sh until then.

## What the backup drive by its file system added

2026-12-22 (bko-backup.md, "Targets and repository layout", BB10's proof's
finding 1 and its review): a machine whose row carries
`repository.drive` goes to `Step::Drive` (app/drive.rs) before the
password; rescue-screens.md, "The backup drive", has the screen and the
password screen's wording.  An encrypted drive that is here but locked is
found by its LUKS container's UUID (`luks_uuid`, 2026-12-23); bko-rescue
doesn't unlock it itself.  `bko-store scan` now names each store's file
system UUID and whether its mount is read-only, and each skipped file
system's UUID (a btrfs copy is skipped as one).  Restore output:
unchanged.

## The +rescue cells

Built 2026-12-23 (script audit, issue 2).  ImgTest2 wants a PASS at its own
sha256 for every binary of an image, and its plan left bko-rescue out "until
RT13".  RT13 and RT14 landed on 2026-12-19 and wrote no row, so an image
passed with a console program that nothing had tested at that digest.

**The cells.**  HoltTest2 has RT14's run as seven cells, `GUEST+rescue`, one
BIOS guest per platform (classes.json `holt.variants`): debian13, freebsd15,
netbsd11, openbsd8, dragonfly6, omnios60 and haiku6.  Plain mode alone: the
screens' flow and the bko-holt calls are the same in both, and a line of the
kernel's on the console can't fail it (RT14's zfs lines).  What full screen
adds is the drawing, which `gate:rescue`'s pty tests hold to the same
interpreter; `HT_RESCUE_UI=full` stays a run by hand and writes no row.

**What a cell tests** is what the next image will carry, not the pin's own
two (rescue-bin's bko-rescue is the pin's too until the next refresh):

- The rescuer is the pinned `--test` image (`img-pin/PLAT`), as `+img`'s.
- ht1.sh and ht1-bsd.sh put two binaries on it, checked by sha256, before
  bko-rescue starts.  In a Test2 run (`T2_CELLS`) they are rescue-bin's
  `PLAT/bko-rescue` (img-refresh-rescue.sh's set, which img-one.sh builds
  from) and the run's own bko-holt (`HT_HOLT_BIN`, CODE's build, which
  img-refresh-holt.sh takes).  A host without that bko-rescue refuses (exit
  2), so the plan places the cell only where it is.  `HT_RESCUE_BIN` and
  `HT_RESCUE_HOLT` name others; by hand with neither, the run drives the
  pinned image's own two.
- **Only two that a round would ship together** (since 2026-12-23): the
  commit that last changed bko-holt's code here must be rescue-bin's `COMMIT`
  or an ancestor of it, `rescue_check`'s rule for a round ("The set and the
  images").  An older bko-rescue needn't know what a newer bko-holt says: with
  the one of 2026-12-17, Haiku's restart (602cbef61, half of it bko-rescue's)
  could only FAIL, and a FAIL counts against the published image.  So while
  rescue-bin is behind holt/, as it is between image rounds, the cells are
  not runnable (`refresh rescue-bin first`, with the build and the command):
  HoltTest2 runs the rest and neither fails nor stops for them, and a note in
  its plan and report names them.  So too with holt/ uncommitted and with
  `--holt-bin`.
- **An older bko-rescue than rescue/'s** (since 2026-12-24) is still one a
  round may ship, where holt/ hasn't moved, so its cells run; but each says
  so, and a note in the plan and the report: `bko-rescue not tested as
  rescue/ has it now`, with the commits since (not of tests, comments,
  documents or version lines alone).  Where a run could tell nothing new the
  cell is not runnable until the refresh: its newest run of the same two
  binaries is a FAIL (a fix in rescue/ isn't in them) and the harness, the
  judge, the guest and the image are what they were (once one has changed it
  runs again: the FAIL may have been that one's; the one-time rescuers of
  openbsd8, omnios60 and dragonfly6, which each host makes with an ID of its
  own, count as changed only when the disk of the host that ran it has), or
  its launcher, bko-store or driver has changed since as well, and the two
  haven't passed with it as it is.  An image that carries that pair then needs
  the refresh, a PASS of the cell and a rebuild (which alone would take the
  same bko-rescue again) or, where its own two haven't failed and the launcher
  and driver haven't moved on with rescue/ (by hand too the image gets the
  checkout's launcher), a run by hand.
- The launcher and bko-store are the checkout's, as the next image's;
  rustic-bko is the pinned image's.
- The row (rows_holt.py) has both sha256s as the image gave them once they
  were in place (`logs/rescue-image.txt`, from its `now:` line), in
  `inputs.bin` and `meta.rescue`, and the image's in `meta.img`.  A PASS
  that lacks the bko-rescue's, or whose image ran another bko-holt than the
  run's, isn't valid.  A run by hand writes its row too (rule `test1`).

**When they are due** (plan.py), where their two binaries go together (above):

| Change | The cells |
|---|---|
| no PASS yet; the last run failed | due (not once rescue/ has moved on from the one that failed: above) |
| rescue-bin's bko-rescue (a refresh) | that platform's due (`changed:bin`) |
| ht1.sh or ht1-bsd.sh (another variant's blocks aside), rescue-drive.py, config-part.py, img-boot.py, boot-test.py, drive.py, screen.py, the platform's launcher, bko-store; judge.py; the guest | due, as for any HoltTest2 cell's harness, judge and guest |
| any bko-holt change but comments, tests and version lines, or one git can't show | due (`holt:pair`): ImgTest2 wants a PASS of the two together |
| a new pinned image | soft-stale |

At first only json.rs, jsonout.rs and the golden plans made them due, since
holt/src changed on 29 of the 31 days to 2026-12-23.  But exec.rs writes most
of the events, and now a bko-holt change costs nothing until rescue-bin is
refreshed: the seven run once per refresh.  The last plain-mode PASS by hand
took 2.4 guest-minutes on debian13, 6.3 on freebsd15,
5.1 on netbsd11, 4.7 on openbsd8, 16.8 on dragonfly6, 21.4 on omnios60 and
5.2 on haiku6: **62 for all seven**, and 21 minutes at least, omnios60's, for
a run that has them all.  HoltTest2All runs them, and since 2026-12-27
SweepTest2 (`holt.rescue.in_sweep`; the user's exception to "Do not widen
SweepTest2"), about 65 guest-minutes a sweep.  A sweep with rescue-bin behind
bko-holt names them as not runnable, and is complete without them.

**What ImgTest2 asks** (plan.py's `judge_rescue`; the row's
`refuse:bko-rescue`).  An image built from 2026-12-24 on (its file name's
day; `holt.rescue.images_from`) needs a PASS of its platform's +rescue cell
with its own bko-rescue and its own bko-holt together: without one it isn't
run, and the plan names the command.  That is the cell; or, where no cell can
run the image's own two, a run by hand, if that can still tell something
(above), or the way to a new image: rescue-bin's refresh if the cell waits
for it, the cell unless its two have passed, the rebuild.  The image's own
two are judged first: their newest run decides, and only where they have none
does a FAIL of that bko-rescue with another bko-holt refuse the image.  Each
host's image is judged by itself, and one refused refuses the cell.  Three
gaps let an image by, and are never silent: the plan's note, the row of the
host's image (`refuse:bko-rescue` SKIP for the first) and the report say

- `bko-rescue untested at its digest`: no run at all, on an image built
  before that day, or of a platform with no +rescue cell;
- `bko-rescue not tested with its image's own bko-holt`: such an image, with
  only another bko-holt's PASS;
- `bko-rescue failed since with another bko-holt than its image's`: its own
  two passed, and a later run with another bko-holt failed.

So the published images of 2026-12-17 still run, and say the first.  No cell
runs their bko-rescue any more: rescue-bin still has it, but holt/ has moved
on, and the refresh replaces it.  Only a run by hand on their own two would
speak for them, and the plan names none: rescue/ and the launchers have moved
on since, and their bko-holt is older than the fixes RT14's runs led to (the
disk chooser on the BSDs and illumos, Haiku's restart), so it is expected to
fail there, and that row would refuse them.

**For a new image,** then: HoltTest2, `img-refresh-holt.sh` and
`img-refresh-rescue.sh`, the +rescue cells (step 6 of "The first image round
after this"), `img-round.sh`, ImgTest2All.  The cells boot the pinned images,
so none runs while a round holds `images/.round.lock` or ImgTest2's panel
holds the pins.

**Not covered:** full screen on a whole machine, UEFI and arm64 sources,
GELI and softraid ("Not done", above), and linux-arm64's bko-rescue, which
no ImgTest2 image carries.  `load --json` off a LUKS and a GELI source, with
no bko-rescue, is the `+json` cells', below.

## The +json cells

Built 2026-12-23 (script audit, issue 25).  bko-rescue always restores with
`load --json`, and what held that second path to the first, `HT_VARIANT=json`
(holt-json.md, "Testing"), was HoltTest1's, run by hand: last on 2026-11-24,
with 102 commits to exec.rs or jsonout.rs since.  Two such runs are HoltTest2's
now (classes.json `holt.variants.json`), about 12 guest-minutes together:
`debian13-stack+json` (LUKS on md RAID, LVM, two disks, UEFI; 5.1) and
`freebsd15-geli+json` (GELI under ZFS; 7.3).

**Why two, not one per platform.**  The +rescue cells already run `load --json
--through close` to its end on all seven platforms, and the code is the same on
each (exec.rs asks only whether it is on Haiku, which haiku6+rescue covers).
But they restore plain sources, read the events only as far as bko-rescue does,
and hold nothing to a text run.  So there is a +json cell where one adds
something: a source with key files (`key_needed`, the private copies, `private`
writes), on Linux and on FreeBSD, the one other platform with such a HoltTest2
source.  With it come the checks +rescue has none of: holt_schema.py over every
event and document; the commands, load.log and verdict the text run's; the
refusals under `BKO_HOLT_NO_COMMIT`; `plan --json`, `--expect-plan` and
`status --json` at each stage.  Softraid (openbsd8-crypt) stays by hand: it is
no HoltTest2 source, having no dump in holt/tests/corpus.

**When they are due** (plan.py): a change of load --json's own
files (`holt.json.protocol`: json.rs and load's jsonout.rs, exec.rs, codes.rs,
plan.rs and status.rs; not of comments or tests alone), or of a bko-holt git
can't show, is `holt:protocol`; the guest's golden plan in partition, assemble
or close; the guest, the judge, the driver less other variants' `# t2-only`
blocks, ht1-json.sh, ht1-json.py, holt_schema.py.  Any other bko-holt change
leaves them soft-stale.  commands.rs, which adds the archiver's
`--json-progress`, is left out: it changes in nearly every wave.  Of the 20
waves that holt code made due from 12-08 to 12-17, 12 would have had them.
HoltTest2All runs them, SweepTest2 doesn't (`holt.json.in_sweep`).

## The app on top (later)

Scoped here so the order is clear; each gets its design when it starts.

- **RT10, the protocol, in holt/** (ui.md, "What bko-holt has to change"):
  `plan --json`, `status --json`, the events with `--json`, `exec::run`
  writing to a sink, stable problem codes, `candidates` with their refusals,
  no prompts under `--json` (`key_needed`, `password_needed`), and
  rustic-bko's `--json-progress` read and sent on as `progress` events.  Its
  own spec first (D12): `holt-json.md`, steps RT10a-RT10p, the core
  RT10a-RT10j before RT12.  It can start any time and needs nothing from
  RT1-RT9.  It must land before RT12.
- **RT11, the first screens:** the `Ui` trait's users, `app/strings.rs` (all
  strings in one place, for translation later).  Keyboard (each system's own
  tool; *Check* `loadkeys`, `kbdcontrol`, `wsconsctl` and `kbd` on the
  images), Machine (the config partition, D11), the Network notice (wired
  only, ui.md's open question 3), Repository (the password, `rustic-bko
  snapshots --json`, the repository ID check).  The shell key on the first
  screen.  Fixtures and scripted tests; no bko-holt protocol needed yet.
- **RT12, the restore screens, on RT10:** Disks (`plan --json` without
  `--map`), Passphrases, Review (the typed serial confirmation, `c` for the
  command plan), `--dry-run` and its banner (see "Dry run"), Restore (load started detached: `systemd-run` on Linux, a
  new session through `setsid` elsewhere; stdout to a file in RAM, followed
  each tick; `l` for the log), Done or not.  Resuming with `status --json`
  after a crash or a reboot.  Restore logs on the stick, compressed by the
  system's `gzip` (*Check* on every image).
- **RT13, the launchers and test hooks** (files above), and the dry-run
  boot entry (see "Dry run").
- **RT14, whole machines:** HoltTest1 `HT_VARIANT=rescue`, every platform.
  The source's `system.json` goes onto the image's config partition in its
  throwaway overlay (a small tool, *Check* whether add-ssh-key.sh's way of
  writing to the partition fits).

## Steps

| | What it builds | Files | Tested by | est. | Needs |
|---|---|---|---|---|---|
| RT1 | The crate; `term/ffi.rs` for the four families; `--abi`; `abi/abi.c`; the comparison script | `rescue/Cargo.toml`, `Cargo.lock`, `src/{main,lib}.rs`, `src/term/ffi.rs`, `abi/` | the header test on a Linux host and on Bigfoot; a build with Debian's cargo | 0.5 d (~300 Rust, ~80 C) | none |
| RT2 | The first cut of the layer: raw mode, size, read with timeout, undiffed output in three line styles with and without colour; the spike's cards; `--check-tty`, `--profile` (first table) | `src/term/{tty,keys,out,profile}.rs`, `src/spike.rs` | unit tests of the decoder and the round trip on a host pty | 0.5 d (~400, most kept) | RT1 |
| RT3 | The spike runs and the header test everywhere; `build-holt.sh`'s `HOLT_CRATE=rescue` (its first part); "What RT3 found" in this doc | `testvm/holttest1d/build-holt.sh`, new `testvm/rescue/spike.py`, a first `screen.py` | the pass criteria above, per platform; PNGs and serial logs kept | 1.5 d | RT2; a free slot per platform's build guest (pick-host); Bigfoot for arm64 |
| RT4 | The layer proper: the profile table from RT3, the capability flags, the complete decoder with the Esc timeout, resize by poll timeout, restore on exit, panic and SIGTERM/SIGHUP; `text.rs` | `src/term/*`, `src/text.rs` | unit tests; fuzz-style decoder and sanitiser tests | 1 d (440-670 with RT1-RT2's part, + 100-150) | RT3 (the decoder and `text.rs` can start beside RT3) |
| RT5 | Screen buffer, diffed redraw, golden-screen and byte-stream harness | `src/screen.rs`, `tests/screens/`, `tests/bytes/` | goldens; the sequence checker; byte budgets | 0.5 d (200-300) | RT2 (beside RT3) |
| RT6 | The widgets, the `Ui` trait, the full-screen runner, `Secret` | `src/widgets/`, `src/ui.rs`, `src/secret.rs` | goldens of every widget in every profile; key handling per widget; `Secret` zeroing | 2 d (1,000-1,300) | RT4, RT5 |
| RT7 | Plain mode | `src/plain.rs` | unit tests on a fake terminal; a pty run | 0.5 d (250-350) | RT6 |
| RT8 | pty harness, fake bko-holt, `--demo` (every widget in a row, for the harness and later spikes; its last page hands a typed passphrase to the fake as a key file and follows the fake's events with the gauge), the long fuzz runs | `testvm/rescue/{screen,drive}.py`, `testvm/rescue/fake-bko-holt`, `src/demo.rs` | `--demo` driven through every widget in both modes; key files checked by the fake | 1 d (~450 Python) | RT6, RT7 |
| RT9 | All seven and linux-arm64 built and pinned; on the images as a tool; checks and manifests; one image round's boot-tests | the RT9 table | boot-test on every image (BIOS and UEFI); `gate:bin` | 1 d, plus the image round's own time | RT4 (RT6-RT8 for a useful `--demo`) |
| RT10 | bko-holt's `--json` protocol, `BKO_HOLT_NO_COMMIT` (D14), the erase gate: spec `holt-json.md` (D12), steps RT10a-RT10p there | `holt/src/load/*`, `holt/src/{main,bugreport,snapcore,recovery}.rs` (json.rs's writer already does what it needs) | holt's unit tests on the fake rescue systems; golden `plan.json`; events in order with `end` last; HoltTest1 `HT_VARIANT=json`; HoltTest2 unchanged | ~8 d core (RT10a-RT10j), ~16 d all (holt-json.md; 3-4 d counted here first) | `holt-json.md` approved; nothing from RT1-RT9 |
| RT11 | The app's first screens: Keyboard, Machine, Network notice, Repository; strings; the config reader (D11) | `src/app/` (and holt/ if D11) | scripted-Ui tests; pty scenarios with fixtures | 2.5 d | RT6, RT7, D11 |
| RT12 | Disks, Passphrases, Review, Restore, Done; detached load and following; resume; restore logs; `--dry-run` and `holt_args.rs`'s test (D14) | `src/app/` | scripted tests; pty scenarios on fixtures recorded from RT10, failures included | 3.5 d | RT10, RT11 |
| RT13 | Launchers on every image; test hooks; fonts; the dry-run GRUB entry (D14) | the RT13 table | boot-test reaching the shell through bko-rescue on every image; ImgTest2's `+img` cells unchanged | 1 d | RT12 (RT11 for a preview) |
| RT14 | HoltTest1 `HT_VARIANT=rescue` (HoltTest2's `GUEST+rescue` since 2026-12-23) | `testvm/holttest1d/ht1.sh`, `ht1-bsd.sh`, a config-partition writer | one guest per platform, plain and full screen | 2.5 d | RT13 |
| | *≈ 21-22 d in all; RT1-RT9 ≈ 8.5 d* | | | | |

Source changes go through High-effort subagents, as the rest of bko's code
does.  Each step is committed on main when its tests pass; nothing is
pushed until the user says so.  `build-holt.sh`, boot-test.py and the
`stick/*/build.sh` scripts are edited by other sessions too: each brief says
which functions it may change, and the diffs stay small.

## Decisions

All approved by the user on 2026-11-19 as recommended.

- **D1. Where the crate lives.** `rescue/` at the top, beside `holt/`
  (*recommended*: a sibling, so `json.rs`'s relative path is short and
  neither crate's build scripts see the other's tree).  Or `holt/rescue/`,
  or `stick/rescue/`.
- **D2. What it takes from holt/.** `holt/src/json.rs` as source by
  `#[path]`, nothing linked (*recommended*: one file, no 57,000-line
  compile in each guest, and only a change to json.rs means a rescue
  rebuild).  Or
  a path dependency on `bko_holt`, which gets the SHA-256 and FAT code too
  at those costs.  Or a copy of json.rs, with a test that it matches.
- **D3. Colour on serial consoles.** Off by default, `--colour on` (or the
  first screen's `C`) to turn it on (*recommended*: `vt100` and `vt220`
  define no colour, the far end is unknown, and a monochrome serial log
  stays readable).  Or on by default, since most IPMI viewers show colour.
- **D4. Where the overrides come from.** Flags and the environment, which
  the launchers set, plus `L` and `C` on the first screen (*recommended*).
  A `settings.json` key later (open question 4: the stick's settings are
  JSON, read by `bko-holt stick`).
  Or flags only.
- **D5. Builds and the pinned set.** `build-holt.sh` builds it
  (`HOLT_CRATE=rescue`) into a set of its own, `rescue-bin`, with its own
  refresh (*recommended*: a bko-rescue change then never moves HoltTest2's
  holt `CODE`, which hashes `holt/**`, and the images' bko-holt pin is
  untouched).  Or into `holt-bin` beside bko-holt, one pin for both.
- **D6. When it goes on the images.** As a tool from RT9, optional, its
  self-checks in every boot-test; the console only at RT13 (*recommended*).
  Changed 2026-12-14 (the user): required on every image from then on,
  still a tool; the console stays RT13's.
  Or nothing on the images until the app is done.
- **D7. How the tests reach a shell once bko-rescue is the console.** Its
  first screen's `s` key, and plain mode's first prompt, become a second
  `MENU` pattern in boot-test.py and img-boot.py, beside the old one
  (*recommended*).  Or keep today's menu as the launcher's first screen,
  with "Restore" as a new item, which keeps the tests as they are but puts
  a menu before the program.
- **D8. The password box.** `*` per character (*recommended*: Whiptail's
  way, and the user sees each key land).  Or nothing shown.
- **D9. Editing in the text box.** Typing and Backspace only in version 1
  (*recommended*: the passphrase box works the same, and it's ~50 lines
  less).  Or Left and Right to move within the field.
- **D10. A terminal smaller than 80x24** (an ssh window): a notice asking
  for 80x24, and `p` for plain mode (*recommended*).  Or draw what fits and
  scroll the canvas.
- **D11. Who reads the config partition** ("Finding the config at boot").
  bko-holt, as a new `bko-holt stick --json` (*recommended*: it already has
  every platform's disk listing, the FAT probe illumos's boot disk needs,
  SHA-256 for `system.json.sha256`, and fake systems to test it on; bko-rescue
  stays a front end).  Or bko-rescue itself, which then needs D2's path
  dependency or copies of that code.  Needed by RT11, adds ~1 d to RT10.
- **D12. The protocol's spec.** A short spec of its own,
  `docs/design/holt-json.md`, from ui.md's section, before RT10
  (*recommended*: problem codes and the `candidates` refusals need settling
  against target.rs, plan.rs and commands.rs).  Or build straight from
  ui.md.
- **D13. The locale over ssh on the non-Linux images.** Add `AcceptEnv LANG
  LC_*` to `stick/bsd/sshd_config.backotter` (and Haiku's sshd setup,
  *Check*) (*recommended*: one line, and without it every ssh session there
  is ASCII).  Or leave it, and let `--lines utf8` force it.
- **D14. A dry run** (the user's request, 2026-11-24): `--dry-run`, with
  the banner, the two locks and the boot entry in "Dry run".  Builds in
  RT10 (holt's `BKO_HOLT_NO_COMMIT`), RT12 (the flag, the banner and
  `holt_args.rs`'s test) and RT13 (the GRUB entry).

## Risks

- **Kernel messages on the console** (a USB disk going away, ZFS, every BSD
  prints to the console) overwrite the screen.  The periodic full redraw
  heals it; the launcher lowers the console's log level where it can
  (Linux: `dmesg -n 1`; *Check* the others).
- **A console stranger than its source suggests.**  The spike covers the
  QEMU consoles; real VGA, real framebuffers and IPMI viewers can still
  differ.  The `L` and `C` keys and the overrides are the way out.  A look
  at the Thinkpad's own screen during a BackShot run would check one real
  machine.
- **Esc over slow or bursty lines.**  A split `ESC [ A` reads as Esc
  (Back), then `[` and `A`.  The timeout is measured in RT3; serial may get
  a longer one.  Back is never destructive.
- **The header test can't see behaviour.**  `--check-tty` and the spike's
  `stty -a` comparison can.
- **9600 baud on an older DragonFly stick.**  Byte budgets are tested, but
  a full frame still takes 3-4 s there.  Images since open question 2 run
  115200; a stick built before still runs 9600, and bko-rescue, going by
  the line's speed, redraws it in full every 5 min instead of every
  minute.  Plain mode stays the fallback.
- **Non-ASCII passphrases.**  A console's keymap and charset may send other
  bytes than the source system's desktop did, so a restored LUKS or
  repository passphrase might not match.  The password box takes bytes as
  they come, and says so when it sees a non-ASCII one.
- **Widgets cost more than counted,** the text view's wrapping and the
  focus rules especially.  The widget estimate is ui.md's own; if those two
  grow, RT6 grows (up to +1 d est.).  The design is cursive's, a known one.
- **Bigfoot** builds and tests arm64 (and had SIGBUS trouble on its USB
  disks before its reboot).  arm64 waits on it, not the rest.
- **Shared files:** `build-holt.sh`, boot-test.py, img-boot.py and the
  image scripts belong to running work of other sessions; changes are small
  and named in each brief.

## Open questions

1. **CP437 box glyphs** (answered: approved 2026-12-09 by the user: keep ASCII,
   no CP437 line style) for DragonFly's syscons and illumos's VGA text
   (bytes 0xB3-0xDA, outside C1) would give real boxes where ASCII is
   planned.  Try it as a fifth spike card (~10 lines), and adopt it only if
   you want a fourth line style?
2. **DragonFly's serial console at 9600 baud** (answered: approved 2026-12-09 by the user:
   raise it to 115200 as the other images have, after checking why 9600 was
   chosen; it takes effect at the next image round; built 2026-12-09.
   Checked first: no reason was recorded.  `bko.9600` came with the image
   (7bd6a3cc); DragonFly 6.4.2's own `/etc/ttys` runs `ttyd0` at
   `std.115200`, and its gettytab has `std.115200`.  Nothing before getty
   uses COM1 (no `boot_serial`, no `/boot.config`), so no loader or kernel
   speed has to match; boot-test.py's `TYPING_RATE` (960 bytes a second)
   is about QEMU's unpaced UART, not the line, and stays.  Built:
   stick/dragonfly/build.sh's gettytab `bko.115200` (`tc=std.115200`) on
   `ttyd0`, checks.sh's `console-serial`; bko-rescue's slow refresh goes by
   the line's output speed (tcgetattr), 19200 baud or less, not by
   `ttyd`, so a stick built before keeps it)
   (gettytab `bko.9600`): raise
   it to 115200 as the other images have, or make plain mode its default?
   *Check* why the image chose 9600 (its sio console default, or more).
3. **ui.md's open question 4** (answered: approved 2026-12-09 by the user with
   holt-json.md's open question 1: a RAM file system bko-rescue mounts,
   Haiku's `ramfs`; built 2026-12-09: before its session, bko-rescue on
   Haiku makes `/var/run/bko-rescue` (0700) and runs `mount -t ramfs` on
   it unless a RAM file system of its own is mounted there already (its
   mark, `.bko-rescue-ramfs`, at the root of a file system other than its
   parent's); the mount is checked to have taken, made 0700 and marked.
   Any failure stops bko-rescue before a secret is written, saying why
   (fail closed: no password file on the stick's BFS).  The session's
   files are wiped as anywhere; the mount stays.  `app::haiku_ram`,
   `secret::ram_step`; unit-tested with the fake system's `mount`, never
   mounted on the Mac.  *Check* left for the next Haiku image round: that
   Haiku's `ramfs` exists and mounts there on the image, as root, and
   that `mount -t ramfs DIR` is its syntax), the repository password on
   Haiku, where `/var/run` isn't in RAM: needed by RT11, not by the layer.
4. **`settings.toml`** (answered: approved 2026-12-09 by the user with holt-json.md's
   open question 4: the settings move to JSON, `settings.json`; built
   2026-12-09: `bko-holt stick` reads it, stick-config.md's "settings.json,
   and editing by hand"; bko-rescue reads nothing of it but the
   repository URLs bko-holt passes on): stick-config.md says it's read with Python's
   `tomllib`, but bko-rescue is Rust with no crates, and Python is only on
   the Linux and Haiku images.  So whoever reads it (D11) needs a small
   TOML-subset reader of its own (~150 lines, with its own limits and
   fuzz-style tests).  Or the stick's settings move to JSON.  Until it's
   decided, `bko-holt stick --json` (RT10k) ignores the file and says so
   (holt-json.md, "bko-holt-stick").
5. **A GateTest2 layer** (answered: decided by CLAUDE.md, the user,
   2026-12-08: OtterGrind2's `rescue` gate layer joins GateTest2 after
   OtterGrind2's first run; brought forward by the user and built
   2026-12-23) (`gate:rescue`: the cargo tests and the pty runs),
   in Test2's plan, which other sessions are changing?
6. **The palette** (answered: approved 2026-12-09 by the user: Whiptail's palette):
   Whiptail's (as above), or something of our own?  RT3
   settles what each console can show, not what looks best.
