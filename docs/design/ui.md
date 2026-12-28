# BackOtter's user interfaces: a Whiptail-style terminal UI on every stick

Status: draft for discussion.  Nothing here is built.  It proposes what
bko-holt has to change so a UI can drive it, and a Whiptail-style 80x24
terminal UI for the rescue sticks (decided 2026-11-09), the default on all
seven.  The Linux stick also gets a full-screen web UI on localhost, from its
own boot entry (decided 2026-11-19; see "The graphical UI on the Linux
stick").  A UI reached over the network, and the backup side's UI, come
later.  Open questions are at the end.

## Goal

bko-holt is a command-line tool for administrators, and stays one.  Most
people restoring a dead machine aren't administrators, and they're doing it
at the worst moment: the machine is gone, the stick is the only thing that
boots, and one wrong disk choice destroys data.  They need a program that
walks them through the restore, shows what will be erased in words they can
check against the hardware, and says plainly what went wrong when something
does.

Non-goals for version 1:

- A graphical UI on the rescue sticks other than Linux's, or by default on
  Linux's (see "The graphical UI on the Linux stick").  The terminal UI comes
  first; the Linux graphical UI follows it.
- Driving a restore from another device over the network (see "Later").
- A UI for the backup side.  The backup tool (`backotter`, which
  `stick-config.md` refers to) isn't built yet; its UI is designed with it.
- Languages other than English.  Strings are kept in one place so that
  translating them later doesn't mean hunting through the code.

## Where a UI runs

There are two places, with very different limits:

1. **The running system**, for backups, choosing a repository, keeping the
   stick up to date, and restoring single files.  There's a working OS with
   its own display, so a graphical UI is reasonable there, later.
2. **The rescue stick**, to rebuild a whole machine.  This document is about
   this one.  The UI runs on whatever console the stick booted to:

| Platform  | Console it gets                          | Display server        |
|-----------|------------------------------------------|-----------------------|
| linux     | fbcon (UEFI), VGA text (BIOS); or serial | none                  |
| freebsd   | vt(4), UTF-8; or serial                  | none                  |
| netbsd    | wscons; or serial                        | none                  |
| openbsd   | wscons; or serial                        | none                  |
| dragonfly | syscons; or serial                       | none                  |
| illumos   | tem; or serial (OmniOS is a server OS)   | none                  |
| haiku     | Haiku's own desktop: a Terminal window   | app_server, always    |

Any of them may also be reached over ssh, when someone rescues a headless
server from another machine.

### The graphical UI on the Linux stick

Decided 2026-11-19: the terminal UI is the default on every stick, and the
Linux stick also offers a graphical UI from its own GRUB entry.  The menu
`stick/make-img.sh` writes gets a fourth entry:

```
BackOtter rescue                        (default: the terminal UI)
BackOtter rescue (graphical)            (new)
BackOtter rescue (safe graphics)        (nomodeset)
BackOtter rescue (serial console ttyS0)
```

- **What it is:** cage (a Wayland compositor that runs one program
  full-screen) runs a small browser, WPE WebKit's `cog`, on a page that
  `bko-rescue` serves on localhost.  The page drives the same steps as the
  terminal UI, through the same bko-holt protocol.
- **Localhost only.**  The server listens on 127.0.0.1 or a Unix socket,
  never on the network, so there's no pairing or encryption to design.
  Opening it to the network is the later step in "Later".
- **Its own casper layer.**  The entry's `layerfs-path=` loads a second
  squashfs with the compositor, Mesa, the browser and fonts.  The image file
  grows, but RAM is used only when someone picks the entry, and the default
  boot stays as slim as today.  The entry passes `bko.ui=gui`, which tells
  the console launcher to start cage instead of the terminal UI.
- **Failure is a reboot.**  The black screen that sank the 2026-11-09 idea
  can't be detected from software, but with the terminal UI as the default,
  recovering is just rebooting and taking the default.  The terminal UI stays
  on another VT (Ctrl+Alt+F2) while the graphical one runs.  There's no
  graphical variant of the safe-graphics entry.
- **Linux only.**  The BSDs, illumos and Haiku have their own boot loaders,
  and Wayland on them is far more work.  Their sticks keep the terminal UI.
- **HTML rather than a native toolkit or a framebuffer GUI,** so that the
  same page later serves a phone or laptop over the network.  A framebuffer
  GUI (DRM/KMS buffers, through Slint or our own drawing) would be a few MB
  instead of an estimated 200 to 400 MB and depend less on the GPU, but it
  would be a second UI used only on this screen.  *Check* the layer's size,
  and whether cog needs Mesa's software GL where no GPU driver attaches.

- **Plain HTML, CSS and JavaScript** (decided 2026-11-19): no framework
  (React and the like), no npm, no bundler, no build step.  The files ship on
  the image as written, in keeping with the no-crates rule on the Rust side.
  JavaScript does what a static page can't: it holds a connection to
  `bko-rescue` (Server-Sent Events or `fetch`) and updates the progress and
  stage ticks as bko-holt's events arrive.  It targets current WebKit (cog)
  only; the later network UI adds Safari, Chrome and Firefox, which handle
  the same plain modern JavaScript.  An estimated few hundred to a couple of
  thousand lines in all.  On the Rust side, `bko-rescue` gets a small
  HTTP/1.1 server (est. 300 to 500 lines) that serves the files, takes the
  answers and passes on the events, so the page and the terminal UI share
  the same logic underneath.

It comes after the terminal UI: both need bko-holt's `--json` protocol, and
the terminal UI's screens prove the flow first.

#### The 2026-11-09 decision, for the record

A framebuffer GUI by default, with this terminal UI as its fallback, was
looked at and turned down on 2026-11-09.  Drawing straight to the framebuffer
needs no display server and adds only a few MB, so size isn't the reason:

- It wouldn't reach most platforms.  It works on Linux, and on FreeBSD and
  NetBSD under UEFI.  OpenBSD (once a GPU driver attaches), DragonFly and
  illumos are impractical or unproven, and BIOS boots come up in text.
  Serial consoles and ssh have no screen at all.
- It isn't safer where it matters.  The erase step would show the same
  words and take the same typed confirmation.
- It fails in new ways.  A program that owns the display also owns
  recovering it, so a monitor power-cycle hours into a restore can leave a
  black screen the kernel's console would have survived.  A black screen
  can't be detected from software, so the fallback can't be automatic.
- It costs far more: an estimated 4,000 to 6,500 lines beyond this UI, and
  testing that needs real GPUs, because QEMU can't stand in for their drivers.

So the stick's default UI is a terminal UI, the same on every platform.
Haiku runs it in a Terminal window.  What changed on 2026-11-19 is the
default: as an opt-in boot entry, the black screen costs a reboot rather
than the restore.

#### The 2026-12-06 decisions

Decided by the user 2026-12-06, not built; they replace the cage and cog
HTML plan above for the Linux stick's graphical UI:

- **Safe graphics only:** the firmware's framebuffer (simpledrm), no GPU
  drivers or blobs.  Whoever picks the graphical entry has a keyboard and a
  mouse attached.
- **`bko-rescue-gui`:** a QtQuick program (software renderer) that cage runs
  full-screen.  It starts `bko-rescue --ui=pipe` and draws the dialogs
  bko-rescue asks for: a skin over bko-rescue, with all the logic staying
  in bko-rescue.  Linux only for now.
- **Order:** it waits until bko-rescue works; the user will say when to
  start it.  Meanwhile `--ui=pipe`'s protocol is kept fit for the GUI.

#### The hand-off from the splash (2026-12-20)

Branch `plymouth`; not a decision of the user's, a rule for whoever builds
the cage entry.  The Linux screen
entries now boot quiet behind a Plymouth splash in the GUI's own
background colour (#1F2937).  The cage entry should take over from it the
way GDM does.  Its unit conflicts with `plymouth-quit.service` and falls
back to it on failure.  It runs `plymouth deactivate` before cage starts,
because cage needs DRM master on the simpledrm card.  Once the first frame
is up it runs `plymouth quit --retain-splash`, with a 20 s timeout.  The
splash then goes straight into the GUI, with no text console in between.
docs/design/plymouth.md, "Hand-off to the GUI (later, not built here)",
has the unit's lines.  On a splash entry a native driver may already have
replaced simpledrm by then (plymouth.md, OQ19).  "Safe graphics only"
above is the GUI's own rule and is unchanged.

#### bko-rescue-gui: the pipe protocol and the skin (2026-12-19)

Status: spec for the first slice, started at the user's word 2026-12-19
on branch `bko-rescue-gui`; built there 2026-12-19 (rescue/src/pipe/,
rescue-gui/) and brought in line with the two reviews' findings
2026-12-20, this text with it.  It defines
`bko-rescue --ui=pipe`, the JSON protocol on it, and `bko-rescue-gui`, the
QtQuick skin that speaks it.  The boot entry, the launcher and the cage
layer wait for RT13 (see "Out of scope").

##### The shape

- `bko-rescue-gui` starts `bko-rescue --ui=pipe ARGS` as its child, with
  the child's stdin and stdout as two pipes and its stderr as a third.
- Every `Ui` call (rescue/src/ui.rs) becomes one JSON message from
  bko-rescue; the GUI draws it and sends back one answer.  bko-rescue keeps
  all the logic: the flow, the checks, bko-holt, the secrets' files.
- The GUI is a skin.  It never reads a disk, never calls bko-holt, never
  decides where the flow goes.  Display-only help (a word's completion, a
  tick when a serial matches) is allowed; bko-rescue checks again and its
  word is final.
- The terminal UI stays the default.  `--ui=pipe` changes nothing else.

##### Framing

- One JSON object per line, UTF-8, ended by `\n`.  No other bytes on
  either pipe: no banner, no prompt, no blank lines.
- bko-rescue to GUI: at most 4 MiB a line.  Only a TextView comes near
  that (the log); pipe.rs keeps its last lines that fit, with a first line
  saying how many were left out.  Every other dialog is far below by the
  `cap::` limits.
- GUI to bko-rescue: at most 64 KiB a line.  bko-rescue reads into one
  fixed buffer of that size, allocated once, wiped after every line and on
  drop.  A longer line is dropped up to its newline and answered with an
  `error`.
- Text bko-rescue sends is always a `Clean` (no controls, one cell a
  character), so the only escapes it writes are `\"`, `\\` and `\n`.
  json.rs's writer does the writing.
- Answers are flat objects: strings, integers, booleans, null, and arrays
  of strings or integers, nothing nested.  bko-rescue reads them with a
  small reader of its own (`pipe/flat.rs`), not json.rs, so a secret
  never passes through a `String` (see "Secrets").
- Unknown fields are ignored both ways.  An unknown `type` or `answer` is
  a fault (see "Errors").

##### The handshake

bko-rescue speaks first, as soon as it starts:

```
{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue","version":"0.1.0","dry_run":false,"os":"linux"}
```

The GUI answers with its own:

```
{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue-gui","version":"0.1.0"}
```

- `bko_rescue_ui` is the protocol's version, one integer.  A new optional
  field keeps it; a new message type, a new answer or a changed meaning
  bumps it.
- bko-rescue waits 10 s for the GUI's hello.  No hello, a first line that
  isn't one, or another version: it sends
  `{"type":"bye","why":"version","want":1}`, says so on stderr, and exits
  3.
- A GUI that gets another version still sends its hello (so bko-rescue
  ends at once), then shows "This bko-rescue-gui speaks version 1;
  bko-rescue speaks N" on its fatal screen.

##### Dialogs: what bko-rescue sends

Every dialog message has `type`, `id`, `chrome` and `buttons`:

- `id`: 1 for the first dialog, one more for each after (a `shell`
  message takes one too).  Ticks carry their dialog's id.
- `chrome`: `{"screen","title","keys","first","banner"}`, Chrome's fields.
  `keys` is null when the TUI would make the key line itself; the GUI then
  makes its own.  `first` is sent but the GUI offers no `L`, `C` or `P`
  (no line styles, no colour switch, no plain mode under the GUI).
  `banner` (the dry run's) is a ribbon across the top of every dialog.
- `buttons`: `[{"label","key","act","n"}]`: `key` a lowercase letter or
  null, `act` one of `ok`, `back`, `shell`, `other`, and `n` only for
  `other`.  Order as given.

| `type` | Ui method | Its fields, as the struct's | Not sent (plain mode's only) |
|---|---|---|---|
| `menu` | `menu` | `text`, `items` (`[[tag, desc]]`, a tag may hold `\n`), `start`, `focus_button`, `after`, `notice` | `plain_text`, `plain_items` |
| `radio` | `radio`, `radio_live` | `text`, `items`, `chosen`, `none`, `after`, `try_it`, `blocked` (`[[row, why]]`), `live` (true from `radio_live`) | `plain_items`, `empty_takes` |
| `choose` | `choose` | `text`, `items`, `chosen`, `none`, `between`, `value`, `focus_field`, `after` | |
| `input` | `input` | `text`, `value`, `max` (at most INPUT_MAX), `label` (null or `[words, cells]`), `after`, `notice` | |
| `password` | `password` | `text`, `after` | |
| `words` | `words` | `text`, `after`, `count` (12), `unique` (4), `word_max` (8), `list` (BIP39's 2048 words) | `plain` |
| `passphrase` | `passphrase` | `text`, `labels`, `after`, `notice` | |
| `question` | `yes_no` | `text`, `yes`, `no`, `no_first`, `esc_no` | |
| `message` | `message` | `text`, `focus`, `esc_back` | |
| `view` | `view` | `lines` | |
| `progress` | `progress` | `text`, `after`, `hidden` (buttons, as `buttons`) | |
| `review` | `review` | `text`, `rows` (`[{"text","expect","width","wrong"}]`), `after`, `blocked`, `notice`, `typed` (the values in) | `plain`, each row's `ask` and `confirmed` |
| `cycle` | `cycle` | `text`, `rows` (`[{"label","choices","start","note"}]`), `after`, `as_was`, `changed`, `cant` | |

`expect` (a serial's last six) goes to the GUI: it is on the screen in the
row already, and it lets the GUI tick a row as it matches.

bko-rescue's other messages:

| `type` | When | Fields |
|---|---|---|
| `hello` | first | above |
| `tick` | while a progress dialog runs | `id`, `text` (null: keep), `pct` (null: no bar), `line`; or `id`, `done: true` |
| `refused` | an answer the dialog doesn't take; the dialog stays | `id`, `notice` |
| `error` | an answer no person could have given | `id` (or null), `why` |
| `shell` | the app asked for a shell (see "Shell and plain mode") | `id` |
| `bye` | just before bko-rescue exits: after its mounts are released and its session's files wiped | `why` (`done`, `quit`, `signal`, `version`, `faults`), `code` |

##### Answers: what the GUI sends

`{"id":N,"answer":A, ...}`, with `A` one of the `Answer` variants:

| `answer` | Means | Extra fields |
|---|---|---|
| `ok` | OK, Enter on the body, or a button whose act is `ok` | the dialog's payload, below |
| `back` | Back, or Esc where Back is | |
| `shell` | Shell, or `s` | |
| `button` | a button whose act is `other` | `n` |
| `quit` | the GUI is going away | none; taken whatever its id |

There is no `plain`: pipe.rs never returns `Answer::Plain`.

| Dialog | `ok`'s payload |
|---|---|
| `menu` | `pick` (the row) |
| `radio` | `pick` (the row, or null when nothing is chosen) |
| `choose` | `pick` (the row, or null), and `typed` (the field's text) when the field holds text and was the last of list and field to have the focus; bko-rescue takes `typed` unless it is blank, else `pick` |
| `input` | `text` |
| `password` | `secret` |
| `words` | `secrets`: the twelve words as typed, letters only |
| `passphrase` | `secrets`, one per label |
| `question` | `yes`: true or false (Esc with `esc_no` is false) |
| `message`, `view`, `progress` | none |
| `review` | none; but every answer to a review (`ok`, `back`, `button`, `shell`) carries `typed`, one string a row, so Commands and Back keep them |
| `cycle` | `choices`, one index a row |

The GUI also sends, without `answer`:

- `{"id":N,"moved":ROW}` from a `live` radio each time the focus (so the
  choice) moves to a row.  pipe.rs calls `moved(ROW)` and goes on waiting.

##### What pipe.rs checks before an answer counts

The full screen's widgets refuse some answers without returning; pipe.rs
does the same, with the same words, and sends `refused`:

| Dialog | Refused when | `notice` |
|---|---|---|
| `radio`, `choose` | `pick` null and nothing typed | the dialog's `none` |
| `radio` | `pick` is a `blocked` row | its why |
| `words` | a word empty, or not on the list | widgets/words.rs's own line ("Word 3 isn't one of the recovery words.") |
| `words` | a word part-typed (the start of more than one word) | "Word 11: type more of it.": never the TUI's "(tha: thank, that)", which would send a key's letters back |
| `password`, `passphrase`, `words` | a secret past `secret::CAP` (a paste) | "That is too long: at most 1024 bytes.", as the TUI's field stops taking characters there |
| `review` | a row not `matches()`, or `blocked` | the first such row's `wrong`, or `blocked` |

Control characters in `text` or `typed` are dropped, as field.rs drops
them from the keyboard.  Words reuse `widgets::words::Words`: pipe.rs types each word's letters
into one and takes its `Secret`, so the rules live in one place.

Anything else wrong in shape (a pick past the list, a text over `max`, the
wrong count of secrets or choices, a missing field) is an `error`, not a
refusal.

##### Progress without blocking

`progress(d, tick)` under the pipe:

1. Send the `progress` dialog.
2. Call `tick()`.  `Done`: send `{"type":"tick","id":N,"done":true}` and
   return `Ok`.  `At`: send a `tick` if `text`, `pct` or `line` differ
   from the last one sent.
3. Wait in `poll` on the protocol fd for at most `next_ms` (at least 10
   ms).  Bytes that come are read into the line buffer; each whole line is
   handled at once, a partial one kept for the next poll.
4. An answer with this id (`button`, `back`, `shell`, `quit`, or `ok` for
   a button whose act is `ok`) returns it.  A stale id is dropped.  Then
   back to 2 when `next_ms` is up.

So the GUI may send Stop, Cancel or `l` (the log) at any moment, and
bko-rescue sees it within one tick.  `tick()` is never called after `Done`.
A caught signal ends the dialog with `Quit`, as plain mode's reads do,
within one poll slice (the poll waits at most 1 s at a time and looks at
the signal flag between slices; no self-pipe).  Writes block: a GUI that stops reading stalls
bko-rescue, as a frozen terminal would.

##### Shell and plain mode under the GUI

`full_screen()` is true for the pipe.  The app then picks the full
screen's texts (the password prompt without "Enter alone for other
choices", Review's rows, the Advanced screen without its plain line), and
the keyboard's `radio_live`.  But there is no terminal to hand back:

- **Shell.**  `run_pipe`'s loop never runs `sys.shell()` (its stdin is the
  pipe).  On `Exit::Shell` it sends `{"type":"shell","id":N}` and waits
  for any answer with that id; then the app runs again at the same step,
  as after a shell.  The GUI shows its own notice: "The shell isn't in the
  graphical screens.  Text console opens one; Back returns here."  Text
  console ends the GUI with exit 21 (below); Back answers `ok`.
- **Plain mode.**  Never: the GUI has no `P`, and pipe.rs never returns
  `Answer::Plain`.  `Exit::Plain` is unreachable under `run_pipe`.

##### Errors and endings

| What | bko-rescue does | The GUI does |
|---|---|---|
| A line that isn't JSON, isn't UTF-8, or is too long | `error` (`not json`, `not utf-8`, `too long`); the dialog stays | treats it as its own bug: fatal screen, `quit` |
| An unknown `answer`, a bad field, an id from the future | `error` (`unknown answer`, `bad field FIELD`, `wrong id`) | the same |
| A stale id (an answer to a dialog already ended) | drops it; one stderr line with the id only | |
| 8 errors in a row with no good answer | `bye` (`faults`), exit 3 | |
| EOF on its stdin | `Quit`: the session's files wiped, exit as a hang-up would | |
| EPIPE writing | `Quit` for this dialog and every later one | |
| An unknown `type` from bko-rescue, or bad JSON | | fatal screen ("bko-rescue said something this GUI doesn't understand"), `quit` |
| bko-rescue exits (EOF on its stdout, then its status) | | fatal screen, below |

An `error` and a stderr line never quote the line they are about: it may
hold a secret.  They name the fault and the field only.

**The fatal screen** says what happened in words (`finished`, exit 0;
`stopped by signal N`, 128 + N; `crashed`, 101, a Rust panic; `version` or
`faults`, 3; any other code as a number), shows the last 40 lines of
bko-rescue's stderr (the GUI keeps its last 64 KiB in memory, never in a
file; controls shown as `?`), and offers:

- **Restart** (the default): bko-rescue again with the same arguments, a
  new session from the first screen.
- **Reboot**: asks first ("Reboot this computer now?  Nothing has been
  written to the disks by this screen.", Reboot or Cancel, the focus on
  Cancel, Esc is Cancel; no letter there, so `b` twice is no yes); only
  its Reboot makes the GUI exit 20 (once bko-rescue has ended, which the
  question says while it hasn't).  Cancel goes back to the fatal screen.
- **Text console**: the GUI exits 21.

The launcher (RT13) acts on 20 and 21; the GUI itself runs no system
command.  It exits 1 on its own failure (QML that won't load, no Qt
binding) and 0 when its window is closed in development.

**Quitting.**  The GUI sends `quit`, closes bko-rescue's stdin, waits 10 s,
then sends SIGTERM to its child's pid (and only that pid), and SIGKILL 50 s
later.  bko-rescue catches SIGTERM and still finishes its cleanup (a
restore's jobs reaped, up to 5 s each, the mounts released, the session's
files wiped) before its bye; SIGKILL would cut that off, so it is only
for one that is truly stuck.  Restart pressed meanwhile waits for the end
("Restarting once bko-rescue has ended"); so do Reboot and Text console.
When the GUI's own event loop ends, it quits bko-rescue the same way,
waiting.  A `quit` sent between dialogs is read at the next dialog; until
then bko-rescue is busy (a scan, a bko-holt call) and the GUI shows
"Working".

##### Secrets

- Secrets go one way only, GUI to bko-rescue, in `secret` and `secrets`.
  bko-rescue never sends one.  Nothing is written to a file, argv or the
  environment on either side.
- In bko-rescue: the line buffer is fixed and wiped after each line.
  `flat.rs` decodes the strings of the keys `secret` and `secrets`
  straight from the buffer into `Secret`s, byte by byte with
  `push_byte`, unescaping as it goes; no `String` holds them.  A secret
  over `secret::CAP` is read to its end and wiped, the key's value
  `Over`, and the dialog refuses it (above): a person can paste one.
- Nothing logs a line's content: not pipe.rs's stderr, not an `error`,
  not a panic message (pipe.rs's `Debug` impls show a secret's length
  only, as `Reply` does).
- In the GUI: password fields use `echoMode: TextInput.Password` and
  `inputMethodHints` with `Qt.ImhSensitiveData | Qt.ImhNoPredictiveText`.
  A secret goes from the field to the answer line and to the child's
  stdin at once; the field is cleared after.  The bridge object never
  holds it in a property.  A secret field keeps at most 1024 bytes of
  UTF-8 (`maximumLength` counts UTF-16 units, so the field trims by
  bytes itself).  `--debug` logs messages to stderr with every `secret`
  and `secrets` value as `<N chars>`, and a `refused` notice that follows
  a password, passphrase or words dialog as its length too.  The Words
  fields, in clear, allow no mouse selection (no copy of a word).
  Lone surrogates from a field are dropped before encoding.  The GUI sets
  RLIMIT_CORE to 0.  On FreeBSD the launcher does so too, before it starts
  Xorg: every typed key passes through Xorg, which is not the GUI's child.
- The limit, said plainly: Python strings and Qt's buffers can't be
  wiped, so copies of a typed secret may stay in the GUI's freed memory
  until it exits.  The stick runs from RAM and the GUI ends with the
  session; the TUI stays the choice where that matters.

##### The Rust side

- **`rescue/src/pipe/`**, new: `mod.rs` (`Pipe`, `impl Ui for Pipe`),
  `wire.rs` (the fds, framing, the fixed buffer, the `Wire` trait:
  read with a timeout, write a line, `now_ms`, so tests use a fake as
  plain.rs's `Line` does), `flat.rs` (the answer reader, secrets into
  `Secret`).  `lib.rs` gets `pub mod pipe;`.
- **`main.rs`**: `--ui tui|pipe` (default `tui`).  `pipe` with `--plain`,
  `--lines`, `--colour` or any mode but the app is a usage error.
  `--ui=pipe` is Linux only for now (elsewhere: "--ui=pipe: Linux only for
  now"); macOS builds and takes it for development, and FreeBSD for the
  BSD port's tests (rescue-gui/bsd-test.sh, 2026-12-20).  A USAGE line, and
  cases in the options tests.
- **`pipe/run.rs`** (built there, not in app/mod.rs, so the terminal's
  path is untouched): `run_pipe(opts) -> i32` repeats `run`'s few lines
  of session setup rather than share a helper split out of `run`.  It
  calls no `Facts::gather` (it reads the terminal); `Where` is this OS
  with `ssh` and `serial` false.  The loop: `Shell` as above; `Done` and
  `Quit` end it, then the same release and wipe as `run`, and only then
  the `bye`.  A signal that comes as the app finishes gives bye `signal`
  and 128 + N.
- **The fds.**  At start `run_pipe` moves the protocol to private fds
  (std's `try_clone_to_owned`, which is `fcntl(F_DUPFD_CLOEXEC)`), then
  puts `/dev/null` on fd 0 and fd 2's file on fd 1 (`dup2`, ffi.rs's
  `dup_onto`, with its header-test symbol), so no child and no stray
  print can write into the protocol.
- **Exit 3**: the handshake failed, or 8 faults in a row.  Other codes as
  today.

Tests, all `cargo test`, no crates:

- A scripted peer (a fake `Wire` that answers what it is sent, by id):
  each dialog type round-trips to the right `Answer`; each refusal keeps
  the dialog and sends the right notice; stale ids are dropped; `moved`
  is called in order; `quit` and EOF give `Quit`; EPIPE gives `Quit` from
  then on; the handshake's good, wrong-version, timeout and junk cases.
- Progress with a fake clock: ticks sent only on change; an answer
  between ticks returns at once; the poll never waits past `next_ms`;
  `tick()` never called after `Done`; a pending signal ends it.
- A golden: one message of each type, as pipe.rs encodes it, in
  `rescue/tests/pipe-samples.jsonl` (checked, reported or blessed by
  `BKO_RESCUE_GOLDEN`, as the screens are).  The GUI's tests read the
  same file, so the two sides can't drift apart unnoticed.
- Secrets: a canary (`hunter2`) through every path, refusals and errors
  included: it comes back as the `Secret`'s bytes, the line buffer is all
  zero after, and it is in no stderr line and no `error`.
- Parity: one existing app test run under `Scripted` and under `Pipe`
  with a peer giving the same replies asks the same `(kind, title)` list.
- The real fds: `FdWire` on a socket pair (data, a timeout within its
  wait, a write, EOF, a failed write); and `rescue/tests/pipe_binary.rs`,
  the binary with `--ui=pipe` on testvm/rescue's fakes (Linux, macOS and
  FreeBSD):
  another version is bye `version` and exit 3, a closed stdin bye `quit`
  129 with the session's files already gone when it is read, SIGTERM to
  its own pid bye `signal` 143, `quit` 0, and every stdout line a JSON
  object.
- Fuzz-style, in the house way (`testkit::Rng`, `fuzz_cases`): random
  bytes, truncated and mutated good answers, huge numbers, invalid UTF-8,
  NULs, over-long lines and nesting, against every dialog type.  It never
  panics, every `Answer` it returns has a good shape (a pick in the list,
  the right count of secrets), and the canary never shows.

##### The skin: rescue-gui/

```
rescue-gui/
  README.md            what it is, how to run and test it
  requirements.txt     PySide6-Essentials, pinned with its hashes
  requirements-pyqt6.txt  PyQt6 instead, pinned, for check.sh's second binding
  check.sh             every test below, on a farm host
  flow-test.sh         from the Mac: bko-rescue built on a farm host, then check.sh's steps there
  bko_rescue_gui/
    __main__.py        python3 -m bko_rescue_gui
    main.py            options, environment, QGuiApplication, the engine
    protocol.py        framing, hello, decode and encode, caps, redaction (no Qt)
    child.py           bko-rescue as a QProcess: start, restart, stderr ring, quit
    bridge.py          the QObject QML sees: the dialog, answer(), press(), moved()
    qtcompat.py        the Qt binding, PySide6 or PyQt6: every Qt name comes from here
    qml/
      qmldir  Main.qml  Theme.qml (singleton)  Frame.qml  ButtonRow.qml
      BkoButton.qml  BkoField.qml  ListBox.qml  PText.qml (a Text, PlainText)
      Paragraphs.qml (text split into paragraphs, each sans or mono)  Notice.qml
      MenuDialog.qml  RadioDialog.qml  ChooseDialog.qml  InputDialog.qml
      PasswordDialog.qml  WordsDialog.qml  PassphraseDialog.qml
      QuestionDialog.qml  MessageDialog.qml  ViewDialog.qml
      ProgressDialog.qml  ReviewDialog.qml  CycleDialog.qml
      ShellNotice.qml  Working.qml  Fatal.qml
  tests/
    test_protocol.py   test_dialogs.py   test_real_rescue.py   shots.py
    fake_rescue.py     harness.py        samples.jsonl         shotdiff.py
```

- Python 3.11 or newer, stdlib only besides a Qt binding.  `protocol.py`
  has no Qt, so its tests run anywhere.
- **The Qt binding** (2026-12-20, Approach A of the BSD port study):
  PySide6 or PyQt6, through `qtcompat.py` only; a test fails if any
  other file imports either.  `BKO_QT_BINDING=pyside6|pyqt6` forces one;
  otherwise PySide6 if it imports, else PyQt6.  The Linux stick and
  FreeBSD use PySide6; OpenBSD 8.0 packages both (pyside6 6.11.2,
  py3-qt6 6.11.0), NetBSD only PyQt6 (PySide6 is in pkgsrc-wip only;
  the port study, gui-ports/report.md).
  `qtcompat` exports PySide6's names (Signal, Slot, Property for PyQt6's
  pyqtSignal, pyqtSlot, pyqtProperty) and smooths what differs: an
  exception in a slot is printed and the loop goes on in both (PyQt6
  aborts under Python's own `sys.excepthook`; `uniform_exceptions()`,
  which main.py calls, installs one that prints); `image_bytes()` reads a
  QImage under both (PyQt6's `constBits()` has no size); QTest loads on
  first use.  QQuickItem has no `boundingRect()` in PyQt6, so code uses
  `width()` and `height()`.  Scoped enums, `exec()`, QProcess's
  QByteArray, a QJSValue for a JS object passed as `"QVariant"` and
  dicts or lists returned through `"QVariant"` properties behave the same.
  `--debug` prints the binding and Qt versions first.
- `main.py`: `bko-rescue-gui [--rescue PATH] [--size WxH]
  [--ready-file PATH] [--debug] [-- ARGS]`, ARGS passed to bko-rescue after
  `--ui=pipe`.  It sets
  `QT_QUICK_BACKEND=software` when unset, and uses QtQuick.Controls'
  Basic style (Material and Universal draw with effects the software
  backend lacks).  Full-screen unless `--size`.
- The child is a `QProcess`, read on `readyReadStandardOutput`, so the
  event loop never blocks on bko-rescue.  Between an answer and the next
  dialog the dialog is greyed and, after 400 ms, "Working" shows.

##### The look

Modern and calm: flat, light, generous spacing; no 1990s bevels.

| Role | Colour |
|---|---|
| Window | `#F3F4F6` |
| Card (the dialog) | `#FFFFFF`, 1 px border `#D1D5DB`, radius 8 |
| Top bar | `#1F2937`, white text: "BackOtter rescue" left, `chrome.screen` right |
| Text / muted text | `#111827` / `#4B5563` |
| Accent (OK, focus ring, chosen row) | `#2563EB`, white text; chosen row `#DBEAFE` |
| Danger (ERASED rows, a notice) | `#B91C1C` on `#FEE2E2` |
| Dry-run ribbon | `#92400E` on `#FEF3C7` |
| Matched (a Review row's tick) | `#15803D` |

Every pair passes WCAG AA for its text size.

- **Fonts**: Noto Sans (fonts-noto-core; Latin, Greek and Cyrillic, all
  `Clean` lets through), DejaVu Sans as the fallback; Noto Sans Mono,
  then DejaVu Sans Mono.  Body 15 px at 768 rows, titles 22 px.  At
  startup, before the QML loads, the skin looks Theme.qml's families up
  in QFontDatabase (`fonts.py`); one that is missing gets one warning on
  stderr and a QFont substitution to its fallback (DejaVu, then
  Liberation, then GNU FreeFont, then the platform's general or fixed
  font, then any fixed-pitch family for the mono, then the first family
  there is), since without it every glyph can be a box with every test
  passing.  `test_dialogs.Fonts` fails where the tests run without them.
- **Monospace where the TUI lines things up with spaces**: list items,
  Cycle labels, Review rows, the view, and any paragraph of `text` whose
  lines hold a run of three spaces after a character, or two after one
  that doesn't end a sentence (`.` `?` `!` `:`), so prose's two spaces
  between sentences stay sans (the Done screen's
  rows); and the restore's stages (two lines or more that begin with a
  mark such as `[ ]`), which have nothing to line up before the first one
  has run.  Everything else in the sans.
- **Spacing** on an 8 px grid; the card at most 960 px wide, centred.
  Buttons right-aligned in the struct's order, the `ok` one filled with
  the accent, the others outlined.
- **Every Text has `textFormat: Text.PlainText`.**  QML's default
  (`AutoText`) would read `<b>` in a disk label as markup.
- **No shader effects**: no shadows, blur, `MultiEffect`, `ShaderEffect`
  or `layer.effect`; borders instead of shadows.  Rectangles, radius,
  plain gradients and short property animations only, which the software
  backend draws.
- **Sizes**: designed at 1024x768; at 800x600 the margins shrink to
  16 px, body to 13 px, lists scroll and a button row that can't fit
  wraps.  Larger screens scale every size by `Screen.height / 768`, at
  most 3, so a 4K firmware framebuffer isn't tiny.
- **Keyboard alone works**, as on the TUI: Tab and Shift+Tab move the
  focus, which always shows (a 2 px accent ring); Enter presses the
  focused button or answers the list; Esc is Back, or No with `esc_no`,
  or Back with `esc_back`; arrows move in lists; Space cycles a Cycle
  row; a button's letter works when the focus isn't in a text field.
  The focus starts where the struct says (`start`, `focus_button`,
  `focus`, `no_first`, `focus_field`).
- **The mouse**: a click focuses a row (in a radio, that chooses it);
  a double-click on a menu row picks it; buttons click.  A progress
  dialog's `hidden` buttons are drawn as small text buttons under the
  gauge: with a mouse, a key that isn't drawn can't be found.
- **Per dialog**: Words as four rows of three numbered fields, in clear,
  letters only, the completion on a line under them; Passphrase's Enter
  moves to the next field, on the last one it is OK; Review's rows each
  with a field `width` cells wide and a tick once it matches; the view
  without wrapping, scrolled by arrows, PgUp, PgDn, Home and End, drawn
  as a ListView of its lines (a log may be ~50k lines, near the 4 MiB
  cap: only the rows on screen are made); the
  keyboard's `try_it` field under its list.

##### Development and tests

All on a Linux farm host picked with `testvm/pick-host --reserve D M`,
never with system Python packages:

- Copy: rsync the worktree (no `target/`, no venvs) to
  `~/backotter-work/rescue-gui-wt` on the host; `flow-test.sh` and
  `bsd-test.sh` each use a copy of their own run's,
  `rescue-gui-wt-TAG` and `rescue-gui-bsd-wt-TAG`, deleted at the end.
- Venv: `~/backotter-work/rescue-gui-venv`, made with `python3 -m venv`,
  then `pip install --require-hashes -r rescue-gui/requirements.txt`; for
  PyQt6, `rescue-gui-venv-pyqt6` from `requirements-pyqt6.txt`.
  Kept between runs; rows in `testvm/janitor-rules.tsv` cover them.  The
  wheel needs a few system libraries (EGL, xkbcommon, fontconfig);
  `check.sh` names any missing, and installing one on a farm host is the
  user's OK (`apt-get install -y`).
- Work: bko-rescue builds and its cargo tests run in `/mnt/bko-ram` under
  `cmp-run.sh --reserve` as user m, `WEAR_TAG=rescue-gui:RUN`, as
  bko-rescue's own tests do.
- Headless: `QT_QPA_PLATFORM=offscreen`, `QT_QUICK_BACKEND=software`.

`rescue-gui/check.sh` runs, in order, all with stdlib `unittest`, under
one binding (`BKO_QT_BINDING`, default pyside6; `VENV` defaults to that
binding's venv), its first line the binding, the Qt and the Python it
used.  Both bindings pass every step; `tests/shotdiff.py A B` compares
two runs' shots pixel by pixel (PySide6 and PyQt6 give identical PNGs on
one host).  An exception in a slot fails the step under both.

1. **Protocol** (`test_protocol.py`, no Qt): every line of
   `rescue/tests/pipe-samples.jsonl` decodes; answers encode to the
   shapes above; the caps; the hello's three cases; redaction (a canary
   never in a `--debug` line).  A missing golden fails, and the skin's
   hand-written `tests/samples.jsonl` (the dialog tests' and the shots')
   must have the golden's shapes: each message's keys, its chrome's and
   its buttons'.
2. **Dialogs** (`test_dialogs.py`, offscreen): `fake_rescue.py` plays
   bko-rescue's side from a script each test writes (the messages to send,
   the answers expected).  For each type: the focus starts right; keys
   (Tab, Enter, Esc, arrows, Space, letters) and clicks give the expected
   answer; a `refused` notice shows and the fields keep their values; a
   live radio sends `moved` per arrow; 200 ticks and a 50k-line view keep
   the event loop responsive (a timer still fires); the child's death
   shows the fatal screen and Restart starts a new one, at once or once a
   stopping child has ended; Reboot (`b` or a click) only asks, and only
   its confirm calls the hook, Cancel and Esc going back; a password
   field is empty after OK, and a paste past 1024 bytes is cut there;
   `main()` in its own process exits 20, 21 and 0 for Reboot, Text
   console and a closed window, its child having had `quit`.
3. **Screenshots** (`shots.py`): each sample at 1024x768, 800x600 and
   1920x1080, as PNGs with an `index.html`, from the fake peer only (a
   real run's Words would be in them, so main.py has no such option).
   They come back to the Mac in `~/backotter-work/rescue-gui-shots/STAMP/`
   for a person to look at; no pixel goldens (fonts differ by host).
4. **The real thing** (`test_real_rescue.py`): `bko-rescue --ui=pipe
   --dry-run --holt testvm/rescue/fake-bko-holt --rustic
   testvm/rescue/fake-rustic-bko` with app-test.py's environment
   (scenario `app-dry`, rustic `lovelace`, its own `BKO_RESCUE_RUN_DIR`,
   `BKO_RESCUE_ASSUME_REACHABLE=1`, fake-ssh first on PATH).  First
   driven by `protocol.py` alone, then through the offscreen GUI by keys:
   Machine (pick row 1), the password (`correct horse`), the backup, the
   disks, the passphrase, Review's serials, the dry run's progress and
   its commands, to Done and out, a screenshot of each screen.
   `flow-test.sh` builds bko-rescue on the host in RAM first (a build
   failure stops it) and fetches the shots.  It checks the handshake; the dry-run banner in
   every dialog's chrome; the fake's log (`BKO_HOLT_NO_COMMIT=1` on every
   bko-holt call, the password file 0600 in a 0700 dir, not in argv or
   the environment, gone at the end); the password in neither process's
   stderr; and the exit code.

The cargo tests run first, on the same host, as the rescue tests do.

##### Out of scope for this slice

- The boot entry, the launcher, cage, and the image layer with Python,
  PySide6 and the fonts: they wait for RT13 (bko-rescue as the console).
  The entry's hand-off from the splash is "The hand-off from the splash",
  above.
- Translations, and the network UI.
- Any change to the TUI or plain mode, and any restore logic in the GUI.
- `--demo --ui=pipe`: later, if cheap.

##### Open questions

1. **The keyboard under cage.**  `radio_live` makes bko-rescue load a
   console keymap; cage's keyboard is XKB, set when cage starts, and a
   Wayland client can't change it.  So "Try it here" tests nothing under
   the GUI yet.  RT13 decides: restart cage with `XKB_DEFAULT_LAYOUT`, or
   another way.
2. **Monospace by a hint.**  The two-space rule above is a guess at which
   text is lined up; a `mono` flag on Clean text would be exact but
   touches the app.  Revisit after the first screenshots.
3. **PySide6 on the image**: pip's wheel in the layer, or Ubuntu's
   `python3-pyside6` packages.  With RT13's layer.

#### FreeBSD on Xorg (BSD step 3)

Status: spec, 2026-12-28, at the user's word ("Start BSD step 3"), on
branch `bko-rescue-gui`.  Built: the skin's side ("The skin's size" below),
the launcher and the test tools.  The tools were tried in a guest while they
were written, under BIOS and UEFI; what that showed is marked "measured,
BIOS guest" or "UEFI guest" below.  The full, repeated runs come next.
Steps 1 and 2 were the second Qt binding and the headless tests on
FreeBSD (`rescue-gui/bsd-test.sh`).

The skin runs on FreeBSD/amd64 under a bare Xorg on the firmware's
framebuffer: driver `vesa` under BIOS, `scfb` under UEFI.  Safe graphics
only, as on Linux: no DRM, no GPU driver, no blobs, no window manager.  The
text UI stays the default.  The user wants the BSDs mainly because they
reveal bugs, so a bug found on the way, in `rescue/` or `rescue-gui/`, is a
result: it is reported even where FreeBSD could be made to work around it.

What this section rests on, and how sure each part is:

- **Measured** (the port study, gui-ports/report.md, 2026-12-20): vesa
  under BIOS drew at 1920x1080, scfb under UEFI at 1280x800, scfb under
  BIOS finds no screen; full screen does nothing without a window manager
  (the skin stayed 1024x768 at 0,0); typing reached a text field, but
  through xdotool, never through a real keyboard.
- **Read in the source** (xorg-server's `bsd_init.c` and `access.c`,
  FreeBSD's `vt_core.c`, Qt's `qxcbwindow.cpp`), not measured.  Marked
  "(source)" below; the tests check each one.

##### The skin's size

`main.py`'s `show()` gets one more case.  `--size WxH` is unchanged and
comes first.  Without it:

| Qt platform | What `show()` does |
|---|---|
| any but `xcb` (cage's `wayland`, `offscreen`) | `showFullScreen()`, as today |
| `xcb` | sets the window's geometry to the screen's, then `showFullScreen()`, then `requestActivate()` |

- **Linux doesn't change.**  Under cage the platform is `wayland`, and the
  compositor sizes the window.  The test is the platform's name, not the OS.
- **A window manager on `xcb`** (a developer's desktop) still gets the
  full-screen request and does what it did; the geometry set before it is
  the one it would give.  So the skin needn't find out whether there is one.
- **`requestActivate()` is needed, not a nicety.**  With no window manager,
  X's keyboard focus follows the pointer, and Qt ignores the focus events
  that come only from the pointer being over a window (source).  Asked to
  activate, and with no window manager to ask, Qt sets the X focus itself,
  once the window is mapped (source).
- **The screen's size** is `QScreen.geometry()` of the primary screen.
  Where Qt reports an empty one (0x0: OpenBSD's wsfb), it is X's root size,
  from libX11 through `ctypes` (`XOpenDisplay`, `XDisplayWidth`,
  `XDisplayHeight`), divided by the window's device pixel ratio.  Qt's xcb
  plugin normally links libX11 already, so this should add no package.  If that fails too,
  the window stays 1024x768 and one line on stderr says so.  FreeBSD isn't
  known to report 0x0, so only a unit test with a fake screen covers this.
- **No following of a later change.**  Neither driver changes mode while X
  runs.

**The smallest screen is 800x600.**  It is the smallest size the look was
designed for and the shots cover.  On `xcb` without `--size`, a smaller
screen in either direction makes the skin print one line with the size and
exit 1.  The launcher then hands over to the text UI, which fits 80x24.
Refusing is the simple rule: at 640x480 a button could end up off the
screen with no window manager to reach it by.  At 800x600 the compact
layout is as today.

A new option, `--ready-file PATH`: the skin creates PATH, empty, once its
first frame is on the screen (`frameSwapped`).  The launcher uses it (below).
If the file can't be made, the skin says so and exits 1: the launcher would
otherwise wait in vain and then stop a session in use.
Linux's hand-off from the splash needs the same moment later.

##### The launcher: `rescue-gui/bko-rescue-gui-x`

POSIX sh, in the style of `stick/bsd/console`, beside the
`bko_rescue_gui` package it starts.  Nothing calls it on an image yet.

    bko-rescue-gui-x [--driver vesa|scfb] [SKIN OPTIONS] [-- BKO-RESCUE ARGS]

- `--driver`, first, overrides the choice (the tests use it to make X fail).
  Everything after it goes to the skin unchanged.
- `BKO_GUI_PYTHON` names the Python; the default is `python3.12`, FreeBSD's
  package, else `python3`.
- `BKO_GUI_X_LIB=1` defines the functions only, for the unit tests.
- It must run as root, as Xorg and bko-rescue must.  Otherwise it says so
  and exits 1.

**What it does, in order:**

1. Picks the driver: `sysctl -n machdep.bootmethod` says `BIOS` (vesa) or
   `UEFI` (scfb).  Any other answer is a failure, with the answer in the
   message.
2. Makes `/var/run/backotter/gui`, mode 0700, in RAM on the stick.  The
   `xorg.conf`, the X cookie, Xorg's log and the skin's stderr go there.
   Nothing it writes holds a typed secret: `--debug` shows each as its
   length.  It also turns core dumps off (`ulimit -c 0`), for Xorg, the skin
   and bko-rescue: a crashed Xorg would leave one, with the last keys in it.
   If programs of an earlier start still run although its launcher was
   killed, it makes nothing and starts nothing: it names their pids and
   exits 1.  The old skin may still be restoring, on Alt+F9.
3. Notes which console is on the screen (`vidcontrol -i active`).
4. Says on the console, for someone who comes back to it, that the screen is
   on Alt+F9 and that Ctrl+C ends it.  Then it starts Xorg and waits, at
   most 30 s, for the display's number from `-displayfd`, or for Xorg to end.
5. Sets the root window: colour `#1F2937` and the arrow pointer
   (`xsetroot -solid`, `-cursor_name left_ptr`).  Without `xsetroot` it goes
   on.
6. Starts the skin, in a session of its own, and waits, at most 120 s, for
   the ready file, or for the skin to end.
7. Waits for the skin to end.
8. Ends the session: waits for bko-rescue, stops Xorg, goes back to the
   console noted in 3, deletes the cookie, and exits.

**The root colour** is the top bar's and the Linux splash's, not the skin's
own light grey as the port study proposed.  A person sees a calm dark screen
rather than a black one that looks dead, and a test can tell a window that
fills the screen from one that doesn't.

**The `xorg.conf`**, written fresh each time:

    Section "ServerFlags"
        Option "AutoAddGPU" "false"
        Option "DontZap" "true"
        Option "DontVTSwitch" "false"
    EndSection
    Section "Module"
        Disable "glx"
    EndSection
    Section "Device"
        Identifier "firmware"
        Driver "vesa"          # or "scfb"
    EndSection
    Section "Screen"
        Identifier "screen"
        Device "firmware"
        DefaultDepth 24
    EndSection

- Naming one driver keeps Xorg from trying `modesetting` and DRM.
- No modes are listed: vesa takes the monitor's own (measured), scfb can
  only keep the firmware's.  A mode named here changes nothing under vesa
  unless `Option "NoDDC"` is there too; the tests set 800x600 and 640x480
  that way.
- GLX is off because the software renderer doesn't use it; the image can
  then leave out Mesa and LLVM.  If the skin turns out to need it, that is a
  finding, and it goes back on.
- Input is left to Xorg's own detection and libinput.

**Xorg's arguments:** `-displayfd 3 -config FILE -configdir EMPTY_DIR
-logfile FILE -auth FILE -nolisten tcp -noreset -s 0 -dpms -dpi 96 vt9`.

- **`vt9`** is `/dev/ttyv8`, FreeBSD's usual place for X.  The rescue image
  logs in on ttyv0 to ttyv7, so nothing reads the terminal behind X.  That
  matters: a console that got the keys too could hold a typed secret.
  X's own terminal does get them (measured, BIOS guest): every key typed
  under X also waits in ttyv8's input, as scan codes, until X ends.
  `stty -cread` doesn't stop it.  So the launcher runs `cat` on ttyv8 into
  `/dev/null` for as long as X runs.
- **`-noreset`**: otherwise Xorg resets when `xsetroot`, its first client,
  leaves, and the colour and pointer are lost.

**Who may connect to X.**  Secrets are typed into it, and any client of an
X server can read every key.

- No TCP: `-nolisten tcp`, said outright although it is the default.  Only
  the Unix socket under `/tmp/.X11-unix` remains.
- A cookie: without `-auth`, Xorg lets in every local user (source).  The
  launcher writes a fresh 16-byte `MIT-MAGIC-COOKIE-1` from `/dev/random` to
  a file only root can read.  It writes the file's few bytes itself with
  `printf`, so the cookie is never in an argument or a variable, and the
  image needs no `xauth`.
- The limit, said plainly: root can still read the keys.  On the stick
  everyone who logs in, over ssh too, is root, as with the text UI.

**Leaving X by hand.**

- **No zapping** (Ctrl+Alt+Backspace): one wrong chord would end a running
  restore.
- **Switching consoles stays possible** (Ctrl+Alt+F1 and on).  It is the way
  out if the screen goes black after the first frame, which software can't
  detect.  The Linux plan keeps the same door open.  It gives away nothing:
  the image's other consoles are root shells already.  Alt+F9 goes back.
- **From that console, Ctrl+C is the way to the text screens.**  The
  launcher waits there, so there is no prompt.  Ctrl+C ends the session as
  TERM does (exit code 130), a running restore with it.  Two lines on the
  console say both, printed before X starts.
- **Coming back, X must draw again.**  Under scfb it doesn't by itself
  (measured, UEFI guest): the screen stays black but for what the skin
  changes next.  The launcher looks five times a second which console is on
  the screen: once a second missed a quick look at the console and back.
  When it is X's again, it runs `xrefresh` at the next look and once more a
  second after the switch.  Not at once: for about 0.05 s after the switch
  the kernel still paints X's terminal, black, over X's picture (measured,
  UEFI guest: a redraw 0 or 0.02 s after the switch was lost 10 times of 10,
  one after 0.05 s or more never).
- **Alt can stay "held" on the text consoles** (measured, BIOS guest, PS/2
  keyboard).  Alt's release after Alt+F9 goes to X, and the kernel misses
  it.  From then on a text console gets Esc before every letter, also after
  X has ended, until Alt is tapped once.  So the text screens would take a
  typed password wrongly.  Not cured yet: the launcher could perhaps reset
  the keyboard when it ends.  It wasn't seen with the USB keyboard of the
  UEFI guest.

**How it ends.**  The launcher runs no reboot and no text UI.  As the
skin's contract says, it reports by exit code and its caller acts.

| What happened | The launcher's exit code | What the caller does |
|---|---|---|
| Reboot (the skin exited 20) | 20 | reboots |
| Text console (the skin exited 21) | 21 | the text UI |
| The skin's window closed (0) | 0 | the text UI |
| No Xorg, no driver, X ended or gave no display within 30 s | 1 | the text UI |
| The skin ended with any other code or by a signal, X dying under it included | 1 | the text UI |
| No first frame within 120 s | 1 | the text UI |
| An earlier start, or what is left of it, still runs | 1 | the text UI |
| A usage error | 2 | the text UI |
| HUP, INT or TERM to the launcher | 128 + the signal's number | the text UI |

So the caller's rule is short: 20 reboots, anything else is the text UI.

- **It never retries the skin.**  A crash would probably come again, and the
  text UI is the safe place.  (OpenBSD's X needs a second try; that is its
  port's.)
- **On a failure** it prints, after the console is back, one line saying
  what failed, the first few `(EE)` lines of Xorg's log or the last lines of
  the skin's stderr, and where the logs are.
- **bko-rescue ends first.**  If the skin crashes, bko-rescue reads the end
  of its input, wipes its files, releases its mounts and exits, as at a
  hang-up; a restore in progress ends with it.  It is no child of the
  launcher, and a text UI started meanwhile would meet it still cleaning up.
  The skin therefore runs in a session of its own (Python's `os.setsid()`
  before the exec, as FreeBSD has no `setsid` command), and the launcher
  waits until no process of that group is left: at most 70 s, longer than
  the skin's own limits for quitting (10 s and 50 s).  After that it says
  which pids are left and goes on.  It never kills them: they may be
  unmounting a disk.
- **Stopping**: TERM to the skin's pid and to Xorg's, no others, never by
  name.  Xorg gets KILL after 10 s.
- **Back to the console.**  Xorg, ending in good order, puts the console in
  text mode and returns to the one it came from (source).  The launcher asks
  for it again with `vidcontrol -s N`, because an Xorg that was killed
  can't.  vt(4) then lets the switch through (source).
- **After an Xorg that was killed** (by the kernel out of memory, or by the
  launcher's own KILL), the switch isn't enough under vesa (measured, BIOS
  guest): the monitor stays in X's mode, on X's last picture, and the
  console's text goes where nobody can see it.  Another Xorg, started and
  ended in good order *before* the switch, brings the console back whole.
  Started after the switch, it brings back text mode with a broken font.  So
  the launcher does the first, for vesa only.  An Xorg that crashes (SEGV)
  puts the mode back by itself.  That guest's console is VGA text mode; a
  console in a graphics mode may behave differently.

##### What the skin may count on under bare X

| Matter | Who sees to it |
|---|---|
| Keyboard focus | the skin's `requestActivate()`; it is X's only lasting client, so nothing takes the focus away |
| The pointer | the launcher's `left_ptr`: a bare root may have none, and a Qt window without its own shows the root's |
| Blanking and DPMS | off (`-s 0 -dpms`): a restore runs for hours with nobody touching a key |
| Key repeat | Xorg's defaults, 660 ms then 25 a second; the tests check that a held key repeats and a short press doesn't |
| Font size | the skin sets every size in pixels, so DPI doesn't matter; `-dpi 96` and `QT_ENABLE_HIGHDPI_SCALING=0` keep Qt from scaling on top of Theme's own `height / 768` |

The launcher also sets `QT_QPA_PLATFORM=xcb`, `QT_QUICK_BACKEND=software`,
`LANG=C.UTF-8`, `DISPLAY` and `XAUTHORITY`, and
`DBUS_SESSION_BUS_ADDRESS=disabled:`.  Without the last one, Qt starts a
D-Bus session bus where `dbus-launch` is installed.  That program stays in
the skin's process group until X ends, so the launcher waited its whole 70 s
for it at every exit (measured, BIOS guest).

##### The keyboard layout: measured only

The skin has no hook for it.  On FreeBSD, bko-rescue doesn't offer the
Keyboard screen at all: its table of native layout names
(`keyboard::NATIVE`) is empty.  So the graphical UI is US English there, as
the text UI is, and this step builds nothing.  It measures, with `setxkbmap`
run by the test beside the running skin and real keys sent after it:

1. Whether `us` to `de nodeadkeys` takes effect in a field that already has
   the focus (`y` and `z` swap, `-` becomes `ß`), without a restart.
2. How long the command takes.
3. Whether `us` comes back.
4. Whether a USB keyboard plugged in afterwards gets the new layout or
   Xorg's default.  A default there would be a trap for someone typing a
   passphrase.

The answers (28 Dec 2026, the same each time they were measured):

1. Yes, in the focused field, without a restart (both guests).
2. 0.01 to 0.08 s.
3. Yes.
4. **Xorg's default** (UEFI guest): what was typed after the new keyboard
   came was US English again.  The first keyboard keeps German: the layout
   belongs to each keyboard.  Whatever sets the layout later must set it
   again for a new keyboard.

##### Tests

All in a throwaway guest on a farm host, through `bsd-test.sh` as now.
Today's steps and their default order stay.  A new word, `screen`, stands
for the display steps:

    rescue-gui/bsd-test.sh HOST pkgs build screen

| Step | Runs in | What it does |
|---|---|---|
| `xpkgs` | guest (`bsd-guest.sh`) | installs xorg-server, the vesa, scfb and libinput drivers, xsetroot, xrefresh and setxkbmap; for the tests only, xset and xdotool (to read the pointer's place, never to type) |
| `launcher` | guest | unit tests of `bko-rescue-gui-x` (`tests/test_launcher.py`), with a fake Xorg and a fake skin: every row of the exit table, the time limits, the cookie file's bytes and mode, the config per driver |
| `efidisk` | guest | makes the UEFI boot disk (below) and hands it to the host |
| `screen-bios`, `screen-uefi` | host (`bsd-host.sh`), then the guest | one boot each, driven by `rescue-gui/bsd-screen.py` |

The skin's own new code (the platform choice, 0x0, the 800x600 limit, the
ready file) gets tests in `test_dialogs.py`, so Linux runs them too.  Linux's
`check.sh` must pass as before.

**One disk, two boots.**  With a `screen` step, `bsd-host.sh` boots a qcow2
overlay of the build image in its RAM dir instead of using `--snapshot`, so
packages and the build are made once and both boots use them.  The cached
image is only read.  The reservation is `--reserve 8 6`, as without them:
every step together filled 5.0 GB.

**UEFI from a BIOS-installed image.**  The image has no EFI partition, so
the UEFI boot adds a small GPT disk, as the port study did.  The guest
makes it during the BIOS boot, with FreeBSD's own `makefs` and `mkimg`: one
FAT partition holding the guest's own `/boot/loader.efi` as
`EFI/BOOT/BOOTX64.EFI`, and `efi/freebsd/loader.env` saying
`rootdev=zfs:zroot/ROOT/default:`.  The loader then matches the kernel, and
no memstick is needed.  `vm-run --uefi --no-secure-boot --disk` boots it
(the loader isn't signed).  Each boot first checks that
`machdep.bootmethod` is what the step's name says.

**The caller.**  In the guest, getty starts a small test caller on ttyv0,
the way the rescue image starts `console`, so the launcher has a real
console under it.  The caller draws a fixed text, runs the launcher when
asked, writes down its exit code, then draws the same text again.

**Real keys and a real mouse.**  `bsd-screen.py` (stdlib Python, on the
host) talks to QEMU over a QMP socket in the RAM dir, given to `vm-run` in
a `--qemu-options` file.  `input-send-event` presses keys on the emulated
keyboard, so they go through the kernel, libinput and XKB as a person's do.
The BIOS boot uses the PS/2 keyboard and mouse, the UEFI boot a USB keyboard
and mouse, so both paths are covered.  The mouse moves in small relative
steps; the script reads where the pointer is, corrects, then clicks.

**Judging the screen.**  By QEMU's `screendump`, which shows what a monitor
would, not what Qt believes:

- **The skin fills the screen**: the dump's size is Xorg's mode, and the
  skin's light window grey is in both bottom corners and at the right edge
  just under the top bar.  (The top bar itself proves nothing: the root has
  its colour.)
- **The pointer shows**: two dumps, the mouse moved between them, differ
  around both of its places.
- **The console is back**: the dump after the launcher's exit equals the one
  taken before it, but for the cursor's cell and the launcher's two lines.
- Every dump is kept as a PNG for a person to look at.

**What each boot runs:**

1. **The dry-run flow**, `test_real_rescue.py`'s, on testvm/rescue's fakes
   (`app-rec-dry`), with `bko-rescue --dry-run`: Machine, the password, the
   backup, the disks, the passphrase, Review with one wrong serial then the
   right ones, the commands, Done and out.  Keys throughout, but for one
   button and one Review field clicked with the mouse.  The typed text must
   reach bko-rescue exactly: the skin's `--debug` log shows Review's `typed`
   values in clear and the secrets' lengths, bko-rescue refuses the wrong
   serial and takes the right ones, and the fake's log passes the checks
   `test_real_rescue.py` makes.  One Review value has capitals, digits and
   shifted signs.  A key that arrives twice (two devices for one keyboard)
   shows here.
2. **A held key** repeats; a 100 ms press gives one character.
3. **The layout's measurements**, above.
4. **Settings**: `xset q` says screen saver 0 and DPMS off; nothing listens
   on TCP 6000 and up; a client without the cookie is refused, as root and
   as another user.
5. **The ways out**, each ending with the exit code, the console back, no
   Xorg, skin or bko-rescue process left, and bko-rescue's session files
   gone:
   - Text console from the end screen: 21.
   - Reboot, confirmed: 20, and the guest's boot time unchanged.
   - KILL to the skin while a password field holds text: 1.
   - KILL to Xorg at the same place: 1.  Here "the console is back" is a
     measurement: if it fails, it is reported, with what brings the picture
     back.
   - SEGV to Xorg at the same place: 1, and no core file.  The same without
     the launcher's limit comes first, to see that the guest writes one.
   - Ctrl+Alt+F1, then Ctrl+C: 130.
   - Xorg can't start (the other boot method's driver): 1, with a reason on
     the console.
   - A stand-in skin that never draws: 1, after a shortened limit.
   - A screen of 640x480: 1, and the console says that it is too small.  At
     800x600 the skin fills the screen.  BIOS only: scfb has no other mode
     than the firmware's.
   - KILL to the launcher, then a second start: 1.  It names the first
     one's Xorg and skin, which go on working.
   - TERM to the launcher: 143.
6. **Consoles**: Ctrl+Alt+F1 shows the text console, Alt+F9 the skin again,
   still taking keys; also when the look at the console is short (from
   about a quarter of a second, twelve times).
7. **No leak**: after the flow, neither ttyv8 nor ttyv0 has unread input.

Only pids the test started are signalled.  The summary, logs and PNGs go to
`~/backotter-work/rescue-gui-shots/freebsd-TAG/` as now; the overlay and the
RAM dir are deleted.  The dumps hold no secret: those fields draw dots, and
the flow never shows recovery words.

What these tests can't show: a real computer's firmware, monitor or
keyboard; a computer with no mouse; a monitor turned off and on during a
restore; hours of running; a screen without EDID; memory and start time on
the stick.

##### Next steps, not built here

1. **The image**: a file-level cut of Qt, PySide6, Python, Xorg and the
   fonts as a second archive (estimated 190 to 210 MiB of RAM), loaded only
   by a "graphical" entry in the loader's menu.
2. **The caller**: `stick/bsd/console` runs `bko-rescue-gui-x` when that
   entry was picked, reboots on 20 and runs the text UI on anything else.
   Ctrl+C on that console reaches `console` too: it must catch it, as it
   does around bko-rescue (`trap ':' INT`).
3. **The keyboard layout under X.**  XKB's names are bko-rescue's own, so X
   needs no table of native names.  It does need bko-rescue to offer the
   Keyboard screen under the pipe on FreeBSD, and a way to ask for a change
   (a new protocol message, or the skin running `setxkbmap`).  A decision
   for the user, once the measurements are in.
4. **A real computer**, BIOS and UEFI.
5. **OpenBSD** (UEFI only, a second try for X, 0x0 screens) and **NetBSD**
   (PyQt6).
6. **Linux's cage launcher**, which can take over this one's exit rules and
   the ready file.

## bko-holt stays a CLI; the UI is a separate program

The UI is a separate binary that runs `bko-holt` and `rustic-bko` the way
an administrator would, and reads their JSON.  It never links bko-holt's
code to call it directly:

- bko-holt keeps its rules: no dependencies, builds with Debian 13's cargo,
  and ships as one file.  A UI toolkit is a dependency.
- Whatever the UI does, an administrator can do by hand with the same
  commands, and the UI can show them (see "Review").  Nothing it does is
  hidden or special.
- The same protocol serves the terminal UI and test harnesses
  (HoltTest1 could read the events instead of parsing text).

Working name: **`bko-rescue`**, the stick's restore program.  It is also the
"restore code" that `stick-config.md`'s "Finding the config at boot" says
reads the config partition, which isn't built either.  So the two are one
program.

## What bko-holt has to change

### Today

- `dump` already writes JSON, and its exit status says unsupported (3).
- `load`'s `plan` and `status` write text for people.
- The writing stages collect their output in a `String` (`exec::run` returns
  `(code, out, err)`) and print it once the whole run is over.  A UI sees
  nothing until the end, and a restore takes hours.
- Problems are plain strings (`target.rs`, `plan.rs`).  The UI could only act
  on them by matching the wording, which breaks as soon as the wording changes.
- With no `--key-file`, cryptsetup asks on the terminal it inherits
  (`run_cmd` passes stdin through).  rustic-bko does the same without
  `--password-file`.  A UI that owns the terminal can't let them.

### `--json` for `load`

One flag.  `plan` and `status` then write one JSON document instead of text,
and the writing stages write events, one JSON object per line, flushed as
they happen.  Exit statuses don't change.  The human text stays the default
and stays as it is.

`plan --json`:

```json
{
  "format": "bko-holt-plan", "schema": 1, "version": "0.3.0",
  "source": {"hostname": "lovelace", "os": {"id": "debian", "version_id": "13"},
             "boot_mode": "uefi", "loader": "grub", "generated": "2026-11-04T02:00:11Z"},
  "disks": [
    {"source": {"name": "vda", "size": 500107862016, "model": "Samsung SSD 870",
                "serial": "S3Z9…", "wwid": "…"},
     "target": {"node": "sdb", "by_id": "/dev/disk/by-id/ata-CT512MX500…",
                "size": 512110190592, "model": "CT512MX500SSD1", "serial": "…",
                "blank": false, "matched_by": "map"}}
  ],
  "candidates": [
    {"node": "sda", "size": 32015679488, "model": "SanDisk Ultra", "serial": "…",
     "blank": false, "refused": "boot_disk"}
  ],
  "erase": ["sdb"],
  "keys": [
    {"group": "luks-root", "names": ["sda3_crypt", "sdb3_crypt"], "kind": "luks",
     "unlock": "passphrase", "given": false}
  ],
  "tokens": [{"container": "sda3_crypt", "kind": "systemd-tpm2"}],
  "problems": [
    {"code": "not_blank", "disk": "vda", "target": "sdb",
     "text": "vda -> /dev/sdb: the target isn't blank (gpt); give --erase /dev/sdb to wipe it"}
  ],
  "notes": [{"code": "pool_renamed", "text": "…"}],
  "stages": [
    {"name": "partition", "commands": [{"argv": ["sfdisk", "…"], "why": "…"}]}
  ]
}
```

- `candidates` lists this machine's whole disks that aren't targets, each
  with why it's refused, if it is (`boot_disk`, `running_root`, `in_use`,
  `use_unknown`,
  `read_only`, `too_small`, `sector_size`).  The mapping screen is built from
  `disks` and `candidates`, and needs nothing else.  `too_small` is the one a
  flag can answer: `--fit-largest PCT` fits the layout to a disk a little
  smaller (`layload.md`, "Fitting a disk of another size"), so a candidate
  refused for it also says how much smaller it is, and the plan the UI then
  asks for carries the percentage it offered.
- `problems` and `notes` keep today's text and add a stable `code`, plus the
  disk or name each one is about.  The codes are a small enum next to the
  strings `target.rs`, `plan.rs` and `commands.rs` already build.  A code
  the UI doesn't know is shown as its text and blocks the restore, like any
  other problem.
- `keys` groups containers the way "Keys follow the original system" in
  `layload.md` does: one entry per prompt, and its `unlock` says whether the
  key is a passphrase to ask for or the temporary key load makes itself.
  `tokens` are the TPM2/FIDO2/clevis enrollments to redo after first boot.
- `stages` holds the same commands the text plan prints, as `argv` arrays.

`status --json` is the stage rows `status::rows` already computes:

```json
{"format": "bko-holt-status", "schema": 1,
 "stages": [{"name": "partition", "state": "done", "why": ""}, …],
 "next": "format"}
```

The writing stages with `--json`, one line each:

```
{"event":"start","format":"bko-holt-events","schema":1,"version":"0.3.0","stages":["partition",…],"commit":true,"log":"/run/bko-holt/log/load.log"}
{"event":"stage","stage":"partition"}
{"event":"skip","stage":"assemble","state":"nothing"}
{"event":"cmd","stage":"format","n":3,"of":9,"argv":["mke2fs","…"],"why":"…"}
{"event":"cmd_done","stage":"format","n":3,"status":0,"secs":1.4}
{"event":"progress","stage":"restore","files":18233,"bytes":4113000448,"total_bytes":61203000000}
{"event":"stage_done","stage":"format"}
{"event":"failed","stage":"boot","text":"grub-install failed (exit status: 1): …","log":"/run/bko-holt/log/load.log"}
{"event":"end","exit":1}
```

- `start` comes first and `end` comes last, always, including after a
  failure.  A UI that sees a `schema` it doesn't know stops before
  `--commit` is ever passed.
- `progress` during `restore` needs rustic-bko to report its progress in
  a form load can read.  rustic-bko is our fork (`backotter` branch), so if
  upstream doesn't have such an output, we add a JSON progress option there.
  Until then, `restore` sends no `progress` events and the UI shows the stage
  as running, with a timer.
- Without `--json`, the text is what it is today, only printed as it goes
  rather than at the end.  That's worth doing on its own: an administrator
  watching a restore today sees nothing for hours.

In the code this means `exec::run` writes to a sink (one implementation
for text, one for JSON) instead of returning strings, with tests using a
sink that collects into a `String` as now.  The JSON writer is
`src/json.rs`'s.

### No prompts under `--json`

With `--json`, `plan` reports a problem (`key_needed`) for every key group
not given by `--key-file`.  It reports `password_needed` when there's
`--repo` without `--password-file`.  So nothing ever prompts on a terminal
the UI owns, and nothing can hang waiting for input nobody sees.

Secrets never travel in the protocol or on a command line.  The UI writes
each passphrase to a file under a private directory in RAM: mode 0700,
files 0600, no trailing newline, as `--key-file` already requires.  It
passes the paths, and deletes the files once `load` exits, whatever the
exit.  That uses only flags load already has.

On Linux and the BSDs, `/run` (or `/var/run`) is in RAM on the stick.  On
Haiku it isn't: `RUN_DIR`'s comment notes Haiku's `/var` is the boot
volume's, and Haiku's stick is read-write BFS, so a password file there
would be written to the stick.  The Haiku build of `bko-rescue` has to make
a RAM file system for these first, or pass the repository password another
way (see open question 4).  Haiku has no LUKS or ZFS keys to worry about,
only the repository password.

## The stick's restore program

### What it looks like

Like `whiptail` or any other ncurses dialog: one modal dialog box per step, centred on a plain background
with a title line, asking one thing.  Its widgets are Whiptail's: a menu, a
radio list, a text box, a password box, a yes/no or message box, a progress
gauge and a scrolling text view, with `<OK>` and `<Back>` buttons in a row
under them.  Tab moves between the list and the buttons, and Enter presses
the one in focus.

`bko-rescue` draws these itself rather than running `whiptail` or `dialog`.
The seven systems don't share one such program (FreeBSD has `bsddialog`, for
one), and a shell script around them can't follow `load`'s events well.

### The terminal it can count on

- **80×24.**  Every screen is laid out for that size, and scrolls rather
  than cuts off.  A bigger terminal gets the same box, centred.  It redraws
  when the terminal is resized (see "Toolkit"), for ssh and Haiku's Terminal.
  Where the console can load a bigger font, the launcher picks the largest
  that still leaves 80×24, so the text is readable on a high-resolution
  screen.
- **VT100 and 8 colours**, nothing more assumed: no terminfo lookups, no
  256 colours, no mouse.  Whiptail's blue background and grey boxes where
  there's colour.  Bold and reverse video for focus, so a monochrome serial
  console still shows it.
- **Colour never carries meaning alone.**  What will be erased says
  ERASES in words.  Some consoles map colours oddly, and a serial log has
  none.
- **Line drawing, with an ASCII fallback** (`+-|`), picked per console:
  UTF-8 box characters on the Linux VT, FreeBSD vt(4), Haiku's Terminal
  and illumos's framebuffer tem (its Terminus fonts carry them); DEC
  special graphics (`ESC ( 0`) on NetBSD and OpenBSD wscons; ASCII on
  DragonFly's syscons, illumos in VGA text mode, and serial consoles
  (`vt100`, `vt220`).  Over ssh, the locale decides between UTF-8 and
  ASCII.  A setting forces any of the three.
- **Keyboard only, with a small set of keys**: arrows, Tab, Enter, Esc,
  Space, Backspace, letters.  No function keys or Alt combinations, which
  serial consoles and some ssh clients don't pass through.  Each screen shows
  its keys on the bottom line.
- **A plain mode** (`bko-rescue --plain`): the same steps as numbered
  questions and answers, one line at a time.  It serves dumb terminals,
  logging a session over serial, and anyone using their own screen reader
  over ssh (with an authorized key put on the stick beforehand).  The images
  carry no speech or braille tools, so the console itself isn't accessible.

### Screens

The flow follows "Finding the config at boot" in `stick-config.md`, which
already says what's chosen and confirmed.  Each step can go back.

1. **Keyboard.**  The layout comes first, because the next thing anyone
   types is a password, and a password typed on the wrong layout fails with
   no clue why.  The UI sets the console's keymap with each system's own tool:
   `loadkeys` on Linux, `kbdcontrol` on FreeBSD and DragonFly, `wsconsctl`
   on NetBSD and OpenBSD, `kbd` on illumos.  On Haiku the layout is the
   desktop's, and over ssh or serial it's the client's, so the step is
   skipped there.
2. **Machine.**  The machines on the stick's config partition.  The one
   whose DMI UUID matches is preselected, as `stick-config.md` says.  Each
   shows its hostname, the date of the newest backup the stick knows of, and
   how old the stick's copy is.  If the config is missing or damaged, the
   user can type a repository location instead.
3. **Network**, only when the repository isn't local and there's no
   working route to it.  Wired DHCP is tried before this screen.  The
   screen lists interfaces, and Wi-Fi networks where the platform can join
   them (see open question 3).
4. **Repository.**  The repository password, then the snapshot list from
   rustic-bko (`snapshots --json`), newest first.  It checks that the
   repository's ID matches the stick's (`stick-config.md`, "Which copy wins").
   The layout JSON comes from the chosen snapshot's `system.json`, or from
   the stick's copy when the repository can't be reached.
5. **Disks.**  `plan --json` with no `--map`: disks matched by identity
   come preselected and marked as such.  A menu lists the source disks and
   where each goes, and choosing one opens a radio list of `candidates`,
   each with its size, model and whole serial, so what's on screen can be
   checked against the label on the disk.  Refused disks are shown with the
   reason, so nobody wonders where a disk went:

   ```
    BackOtter rescue

     ┌──────────────────── Disk 1 of 2: where does it go? ────────────────────┐
     │                                                                        │
     │ From the backup of lovelace:                                           │
     │   vda  500 GB  Samsung SSD 870 EVO  serial S6PNNX0T123456A             │
     │                                                                        │
     │ Put it on this disk of this machine:                                   │
     │  ┌──────────────────────────────────────────────────────────────────┐  │
     │  │ (*) sdb   512 GB  CT512MX500SSD1      2213E6123456               │  │
     │  │ ( ) sdc   2.0 TB  WDC WD20EFRX-68E    WD-WX52D1234567            │  │
     │  └──────────────────────────────────────────────────────────────────┘  │
     │                                                                        │
     │ Not offered: sda  32 GB  SanDisk Ultra: this stick, never a target     │
     │                                                                        │
     │                      <  OK  >            < Back >                      │
     └────────────────────────────────────────────────────────────────────────┘

    Arrows move | Space selects | Tab goes to the buttons | Enter confirms
   ```

6. **Passphrases**, when the layout has encryption: one per entry in
   `keys` that's a passphrase, each typed twice.  The screen says which
   containers share it and that it may differ from the old one.  Any `tokens`
   are listed as things to enroll again after the first boot.
7. **Review.**  `plan --json` again, now with `--map` and the key files.
   It shows the hostname, the backup's date, and each disk that will be
   erased with its size, model and serial.  Any problem left blocks the
   next step and says what to do about it.  `c` shows the full command plan,
   the same text `bko-holt load` prints, for anyone who wants to read every
   command first.  To go on, the user types the last six characters of each
   erased disk's serial, as shown beside it, or its size and model where it
   has none.  A kernel name such as `sdb` can't be checked against the
   hardware.  That typed confirmation is the only one.  `bko-rescue` compares
   it, then passes the node names as `--erase`, with `--commit`, and load
   doesn't ask again (`layload.md`, "Safety", rule 2).
8. **Restore.**  `load --through close --json`: the stages with ticks, the
   current command, a progress bar during `restore`, and `l` to show the
   end of the log.  Esc doesn't cancel the restore.  Cancelling asks first,
   and then stops only between commands.
9. **Done, or not.**  On success: what to do after the first boot
   (re-enroll tokens), then remove the stick and reboot.  On failure: the
   stage and its error in full, where the log was saved (the stick's
   `restore-logs/`, as `stick-config.md` says), and the choices to try that
   stage again, open a shell, or power off.

Starting again after a failed or interrupted restore needs no state file.
`bko-rescue` runs `status --json` once the machine and disks are chosen, and
if stages are already done, offers to go on from the next one.
`layload.md`'s stages check the disks themselves, so this works across
reboots too.

The restore outlives the UI.  `bko-rescue` doesn't run `load` as its own
child: it starts it with stdout going to a file in RAM, and follows that file.
On Linux that takes a unit of its own (`systemd-run`), because tty1's console
runs inside `getty@tty1`, and systemd kills everything in that unit's control
group when the unit stops.  Elsewhere it's a new session.  If the UI crashes,
the console restarts it, it finds `load` still running, and it carries on
following.  Where a restore is several runs of `load` (Go on, Start again),
the ones to come went with the old `bko-rescue`: the new one says the restore
isn't over, and goes on from the first screen.  While the `bko-rescue` that
started the restore is still open, another one only looks on: it wipes none of
its files, and restarts nothing.  So that this file stays small, `progress`
events come at most once a second, and load's JSON writer ignores write errors
as its log does.

A shell is always one key away on the first screen (and from the failure
screen), for administrators who'd rather type `bko-holt load` themselves.

### Toolkit

Decided 2026-11-19: **our own small layer, with no crates.**  It is
termios raw mode, the window size, `poll` on standard input and a handful
of VT100 escape sequences, with the widgets above on top: about 1,400 to
1,900 lines.  It uses hand-written `extern "C"` declarations the way
`holt/src/sys.rs` does, so bko-rescue keeps bko-holt's rules (no
dependencies, Debian 13's cargo, one file) and builds the way
`testvm/holttest1d/build-holt.sh` builds bko-holt.

Why not a library (researched 2026-11-19, each claim checked against
crate and kernel source):

- **The Rust terminal crates send the wrong colour codes.**  crossterm and
  termion write even the 8 basic colours as 256-colour codes
  (`ESC[38;5;Nm`, `ESC[48;5;Nm`), with no way to ask for SGR 30–37/40–47.
  OpenBSD's wscons and DragonFly's syscons have no case for 38 and 48, so
  they read the numbers that follow as blink, underline and reverse, which
  also corrupts the reverse-video focus mark.  NetBSD's wscons drops the
  colour on a screen without 256 colours (VGA text).  The Linux VT,
  FreeBSD's teken and illumos's tem cope.
- **ratatui 0.29** (0.30 needs Rust 1.86) builds with Rust 1.85 once
  `instability` is held at 0.3.10, and crossterm 0.28 is in the ports of
  helix or television on Haiku, OmniOS and all four BSDs.  But it is only
  usable with a backend of our own, which is the hard half of our own layer
  anyway, plus 37 to 52 vendored crates.  termion has no resize handling;
  termwiz doesn't build on Haiku or DragonFly and needs terminfo.
- **cursive** has the closest widgets and a Whiptail-like theme, but the
  same colour codes, Unicode box characters with no ASCII fallback, and
  about 60 crates.  Its Dialog, SelectView and EditView are the model for
  ours.
- **curses**, through declarations of our own: NetBSD's curses has its own
  constants (attribute bits, ACS, key codes), so one set of declarations
  doesn't fit all seven, and curses brings back terminfo.  The images show
  why that matters: FreeBSD has only termcap.db, and DragonFly's serial
  console sets `TERM=dialup`, which its ncurses can't fall back from.
- **Running whiptail, dialog or bsddialog**: none ships on all seven, and
  one process per screen can't follow load's events.
- **Other languages**: Go doesn't run on Haiku without forks, Python is
  only on Linux and Haiku, and newt, CDK, notcurses and termbox2 each miss
  several platforms or need terminfo.  termbox2, bsddialog, OmniOS kayak's
  `dialog.rc` and DragonFly's `dfuife_curses` are useful reference code.

What the layer has to get right per platform:

- **Each platform's `struct termios`, `TCSA*`, `TIOCGWINSZ` and
  `SIGWINCH`**, in four families of `cfg` constants copied from the `libc`
  crate.  Except Haiku: libc has the layout from before R1/beta6, so ours
  comes from beta6's `termios.h`, and settings are only ever changed by
  reading them, editing and writing them back.
- **`poll`'s `nfds_t`** is an unsigned long on Linux, illumos and Haiku and
  an unsigned int on the four BSDs.
- **illumos has no `cfmakeraw`**, so raw mode clears the flags by hand on
  every platform.
- **Serial consoles report a 0×0 window.**  The launcher sets 80×24 with
  `stty` before drawing.
- **illumos's tem prints an escape sequence it doesn't know**, so
  `ESC ( 0` shows as `(0` there.  The layer sends only the sequences each
  console is known to take.
- **The terminal is put back on a panic** as well as on exit.
- **Resizes are noticed by `poll` timing out** and asking for the window
  size again, rather than in a signal handler.

Before building screens, a spike checks the consoles rather than choosing
a library: draw a box, a list, a gauge and a password field on every
platform's text console and over serial, OpenBSD and DragonFly first.  A
test in each guest compares our struct sizes and field offsets with the C
headers.

## Testing

- The protocol: holt's unit tests, on the fake rescue systems
  `src/load/` already uses.  The JSON documents get checked field by field,
  and the events for a run with a failing command arrive in order with `end`
  last.
- The UI's screens: drive `bko-rescue` through a pty with scripted
  keystrokes against a fake `bko-holt` that replays recorded JSON.  That
  covers every screen, including failures, with no disks.
- Whole machines: `boot-test.py` already boots each image and runs checks
  inside it.  A HoltTest1 variant drives `bko-rescue` over the guest's serial
  console instead of calling `bko-holt load` directly, so every platform's
  real console gets exercised, in plain mode and full-screen mode.

## Later

### Restoring from another device

Postponed on 2026-11-19, for a later discussion: the same web UI, reached
from a phone or laptop over the network, from any platform's stick.  Notes
so far:

- The terminal UI brings the network up first, then offers "continue on
  another device", showing the URL and a one-time pairing code.  A version 2
  QR code (25×25 modules, about 29 columns by 15 rows in half-block
  characters) fits on 80×24 where the console can draw `▀▄█`.
- One controller at a time; the terminal UI shows who is connected and can
  take control back.
- Passwords would cross the network, so it needs TLS (a crate, or an
  external program) or a private link: USB tethering from the phone, or the
  stick as a Wi-Fi access point.
- It reopens the 2026-11-08 decision to keep the images wired only.
- A login secret on the config partition would let a machine with no screen
  be restored from a laptop.

### The backup side

The running system's UI comes with the backup tool.  Its choices, for when
that's designed:

- **A native toolkit per desktop**: GTK 4 / libadwaita for GNOME, Qt 6
  for KDE (Qt also runs on Haiku).  It looks right, at the cost of two code
  bases.
- **One cross-platform Rust toolkit**: Slint (X11, Wayland, macOS,
  Windows), or egui / iced.  One code base, which looks less native.
- **A local web UI** (`backotter serve` on localhost): any browser is the
  GUI, and it also serves restoring a headless server from another machine.
  The cost is a web server in the backup tool and the authentication that
  comes with one.

Whichever it is, it drives the backup tool through a protocol like
`load --json`'s, not by linking it.

## Open questions

1. **Who is the target user** for version 1: administrators who'd like a
   friendlier restore, or anyone at all?  This sets how much the screens
   explain, and how soon the backup side's GUI matters.
2. **The name**: `bko-rescue`, or something else?
3. **Wi-Fi on the stick.**  Each platform has its own tools (iwd or
   wpa_supplicant on Linux, wpa_supplicant and ifconfig on the BSDs, nothing
   much on illumos).  Version 1 could support wired networks only, and say
   so on the Network screen.
4. **The repository password on Haiku** (answered: approved 2026-12-09 by
   the user with holt-json.md's open question 1: a RAM file system
   bko-rescue mounts, Haiku's `ramfs`; built 2026-12-09, rescue-tui.md's
   open question 3; *Check* on the next Haiku image that `ramfs` mounts
   there): a RAM file system made by
   `bko-rescue`, or a way to pass it to rustic-bko other than a file?
   rustic's options for that need checking against our fork.

Answered:

- **Does the no-dependencies rule extend to `bko-rescue`?**  Yes, in
  effect: the toolkit is our own layer (see "Toolkit"), 2026-11-19.
- **Progress from rustic-bko**: upstream rustic has printed it as JSON
  since v0.11.3 (`--json-progress`, one NDJSON status line per interval on
  standard output: percent, bytes done and total, seconds elapsed and
  remaining).  It carries no phase name or schema version, and a restore's
  errors stay text on standard error, so bko-holt reads it and re-emits it
  as its own versioned `progress` events.  Front ends never parse
  rustic-bko's progress.  (bko-rescue does run rustic-bko itself for
  `cat config` and `snapshots --json`, and reads those answers.)
