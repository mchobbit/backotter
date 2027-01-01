# The fault in Rust before 1.100, and the flag that keeps it out

## In short

Rust compilers before version 1.100.0 can make a wrong program from correct
source code, and they give no error or warning. So every release build of BackOtter
passes one extra flag to the compiler, `-C llvm-args=-unroll-runtime=false`,
which turns off the step that goes wrong. We have not seen a BackOtter program
give a wrong result because of this fault, but a backup program must not take
the risk.

The fault is [Rust issue 164297](https://github.com/rust-lang/rust/issues/164297).
We use that number as a search word: `git grep 164297` finds every place in
this repository that deals with it.

## What goes wrong

Rust uses LLVM, a separate project, to make the machine code. LLVM makes loops
faster by "unrolling" them. Instead of one round at a time, the program does,
for example, eight rounds in one go. A few rounds are then left over, and they
get a small loop of their own.

Often the number of rounds is known only when the program runs. LLVM then adds
code that works out how many rounds are left over. In the faulty versions, LLVM
changes the first loop but keeps an old note about the value that comes out of
it. If a second loop starts from that value, LLVM can use the old note and make
a wrong second loop.

This small program shows it:

```rust
// A small list of at most 8 numbers.
struct List {
    items: [i32; 8],
    used: usize,
}

// Puts 1, 2 or 3 numbers in the list, then takes them out again and adds them up.
fn total(n: u16) -> i32 {
    let mut list = List { items: [0; 8], used: 0 };
    for i in 0..n % 3 + 1 {
        unsafe { *list.items.as_mut_ptr().add(list.used) = i as i32 };
        list.used += 1;
    }
    let mut sum = 0;
    while list.used > 0 {
        list.used -= 1;
        sum += list.items[list.used];
    }
    sum
}

fn main() {
    let n = std::env::args().nth(1).map_or(0, |a| a.parse().unwrap());
    println!("{}", total(n));
}
```

The first loop puts numbers in the list, and `list.used` counts them. The
second loop starts from that count. `total(2)` puts in 0, 1 and 2, so the
answer must be 3.

With Debian's Rust 1.96.0, on x86-64 (tested):

| Command | Answers for 0, 1, 2, 3, 4, 5 | |
|---|---|---|
| `rustc -C opt-level=3 -C lto=off` | 0 1 3 0 1 3 | right |
| `rustc -C opt-level=3 -C lto=fat` | 0 0 0 0 0 0 | **wrong**, with no message |
| the same, with the flag | 0 1 3 0 1 3 | right |

The wrong program can also stop with an error. On NetBSD the same example says
"index out of bounds: the len is 8 but the index is 0", which can't happen in
a correct program.

"lto=fat" means that the compiler improves the whole program as one piece. All
our programs are built that way (`lto = true` or `"fat"` in their
`Cargo.toml`), so the wrong case is our case. A "FAST" build of rustic-bko
(`FAST=1`, `BUILD-INFO` says "profile fast") doesn't do this. The example comes
out right that way with every Rust that we tried, so a FAST build is less
exposed. But we have not shown that it is safe.

## Which Rust versions have it

The short rule: **every Rust before 1.100.0 that we looked at has the faulty
code.** From 1.96.0 on it really goes wrong in our tests. With 1.94.1 and
1.95.0 we could not make it go wrong.

`rustc -vV` prints the Rust version and the version of the LLVM inside it. The
repair is in LLVM, so the LLVM version decides.

| Rust | LLVM | Faulty code in it? | Does the example go wrong? | How we know |
|---|---|---|---|---|
| 1.85.1 | 19.1.7 | **yes** | not tested | tested: LLVM's own test |
| 1.91.0 | 21.1.2 | **yes** | not tested | tested: LLVM's own test |
| 1.94.1 | 21.1.8 | **yes** | no | tested, both |
| 1.95.0 | 22.1.2 | **yes** | no | tested, both; read in the source |
| 1.96.0 | 22.1.2 | **yes** | **yes**, with Debian's (LLVM 22.1.8) | tested; read in the source |
| 1.96.1 | 22.1.2 | **yes** | **yes**, with NetBSD's (LLVM 21.1.8) | tested; read in the source |
| 1.97.1 | 22.1.6 | **yes** | not tested | read in the source |
| 1.98.0 | not looked up | **yes** | **yes** | stated by the issue |
| 1.98.1 | 22.1.8 | **yes** | **yes**, in our FreeBSD and OpenBSD guests | tested; read in the source |
| 1.99.0 | not looked up | **yes** | **yes** | stated by the issue |
| 1.99.1 | 23.1.1 | **yes** | **yes**, in our OmniOS r58 guest | tested; read in the source |
| nightly-2026-10-31 (says "1.101.0-nightly") | 23.1.4 | **yes** | **yes** | tested, both; read in the source |
| 1.100.0, 1.100.1 | 23.1.5 | no | not tested | read in the source: the repair is in it |
| 1.101.0 | 23.1.8 | no | no | tested, both; read in the source |

"Tested, both" means that we ran two tests. One is the example. The other is
the test that LLVM's own developers wrote for the repair: it fails with the
LLVM of 1.85.1, 1.91.0, 1.94.1, 1.95.0 and the nightly, and passes with that of
1.101.0. With the flag it passes everywhere. We did not try the example with
Rust older than 1.94.1.

- **The repair** is [LLVM pull request 234202](https://github.com/llvm/llvm-project/pull/234202),
  of 2026-10-21. It is one line. LLVM has it from 23.1.5 on. LLVM 22 did not
  get it: 22.1.9 still has the fault. (Read in the source.)
- **Why it shows only from 1.96.0.** The issue names a change in Rust 1.96.0
  ([pull request 153446](https://github.com/rust-lang/rust/pull/153446)) as
  the start. That change gave the compiler's steps another order. The faulty
  step was there before, but it now meets such loops far more often. (The
  link is stated by the issue; the reason is our conclusion.)
- **1.94.1 and 1.95.0 are the versions that we build with.** The example comes
  out right with them. So do 78 other forms of it, of which 26 go wrong
  with the nightly. We also searched the machine code of our programs for this
  damage: all five Rust programs built for Linux with 1.95.0, and three of them
  with 1.94.1 (bko-holt, bko-mondo, bko-rescue; one function could not be read).
  We found none. That does not prove that these versions never go wrong. So
  they get the flag too.

## The flag and what it costs

```
RUSTFLAGS='-C llvm-args=-unroll-runtime=false'
```

`RUSTFLAGS` is an environment variable. Cargo passes its content to each run of
the compiler. The flag tells LLVM: don't unroll a loop when the number of
rounds is known only at run time. LLVM still unrolls loops with a fixed number
of rounds. If LLVM ever drops this option, the build stops with an error. It
does not go on without it.

We measured the cost with Rust 1.95.0 on Linux, x86-64. The numbers are
medians:

| What | With the flag | Without | Runs of each |
|---|---|---|---|
| rustic-bko: back up 2.1 GB, 40,000 files | 4.65 s | 4.72 s | 7 |
| rustic-bko: back up again, nothing changed | 1.37 s | 1.40 s | 7 |
| rustic-bko: check and read all data | 3.13 s | 3.22 s | 12 |
| rustic-bko: restore | 3.44 s | 3.45 s | 12 |
| bko-holt: SHA-256, in MB/s | 264 | 265 | 7 |
| bko-mondo: unpack gzip, in MB/s | 171 | 172 | 7 |
| size of rustic-bko | 29.9 MB | 30.2 MB | |
| size of bko-holt | 14.9 MB | 15.0 MB | |

The runs differ from each other by more than the flag does. So we found no
cost in speed, and the programs get about 1% smaller (bko-mondo: 3%). Not
measured yet: speed on other systems, and on ARM.

## Every build that carries it

Each script has the same few lines: a comment with the issue's number and
this file's name, and `UNROLL_FIX='-C llvm-args=-unroll-runtime=false'`.
**The flag is always on, also where it isn't needed.** It does no harm there,
and nobody has to remember it when a system's Rust changes.

"Rust today" is what the builder had on 2026-12-28. "Yes" means: this Rust
goes wrong in our tests. "Yes, to be safe" means: the faulty code is in it, but
we never saw it go wrong.

| Script | Program | System | Rust today | Needs the flag? |
|---|---|---|---|---|
| `stick/build-round.sh`, through `build-backotter.sh` in the rustic fork | rustic-bko | Linux, x86-64 and ARM | 1.95.0 | yes, to be safe |
| `stick/build-rustic-native.sh` (started by `stick/freebsd/build-rustic.sh` and so on) | rustic-bko | FreeBSD 14 | 1.98.1 | **yes** |
| | | NetBSD 11 | 1.96.1 | **yes** |
| | | OpenBSD 8 | 1.98.1 | **yes** |
| | | illumos (OmniOS r58) | 1.99.1 | **yes** |
| `stick/dragonfly/build-rustic.sh` | rustic-bko | DragonFly | nightly-2026-10-31 | **yes** |
| `stick/haiku/build-rustic.sh` | rustic-bko | Haiku | 1.94.1 | yes, to be safe |
| `testvm/holttest1d/build-holt.sh linux` | bko-holt, bko-backup, bko-mondo, bko-rescue | Linux | 1.95.0 | yes, to be safe |
| `testvm/holttest1d/build-holt.sh SYSTEM` | bko-rescue (and bko-holt, when asked) | FreeBSD, OpenBSD | 1.98.1 | **yes** |
| | | NetBSD | 1.96.1 | **yes** |
| | | DragonFly | 1.98.1 | **yes** |
| | | illumos (OmniOS r60) | 1.100.1 | no |
| | | Haiku | 1.94.1 | yes, to be safe |
| `testvm/holttest1d/holt-cross.sh` | bko-holt | FreeBSD, NetBSD, illumos, OpenBSD, DragonFly | 1.95.0 | yes, to be safe |
| `testvm/bko-backup-proof/build.sh` | bko-holt, bko-backup (for a test) | Linux | 1.95.0 | yes, to be safe |
| `testvm/og2/og2lib/faultguest.py`, `layouts.py`; `testvm/og2/fuzz/og2-fuzz` | bko-holt, og2-replay and the planner bs2_plan (for OtterGrind2's tests) | Linux | 1.95.0 | yes, to be safe |
| `testvm/backshot2/bs2all` | the planner bs2_plan (for BackShot2's tests) | Linux | 1.95.0 | yes, to be safe |
| the commands in `holt/README.md` and `mondo/README.md` | bko-holt, bko-mondo | your own machine | yours | yes, before 1.100.0 |

restic-bko is not in the table. It is written in Go, which doesn't use LLVM.

Other builds without the flag:

- Tests (`cargo test`): we don't ship them. The planner bs2_plan is the
  exception. It is a test program, but OtterGrind2 and BackShot2 trust its
  answers, so it gets the flag.
- Tools of other people that we use only for our builds and tests. We don't ship
  them:
  - cargo-zigbuild, which `stick/zig-tools.sh` installs.
  - The program `bcachefs`, which `testvm/holttest1d/make-bcachefs-tools.sh`
    builds with `make` and Debian 13's Rust, 1.85.1. That Rust has the faulty
    code. HoltTest1 uses this program for sources with bcachefs. We have not
    seen it go wrong. But if such a test fails for no clear reason, think of
    this.
  - redoxfs and redox_installer, which `testvm/make-redox.sh` tells you to
    install with Rust 1.94.1. It uses them to make the Redox guest.

`testvm/test2/tests/test_rust_164297.py` guards this table. It fails when a
script in `stick/`, `testvm/` or `rescue-gui/` makes a release build with cargo
without the flag. It reads the text of the scripts, so it can miss a command
that a script puts together from variables. It doesn't see a build that `make`
starts, or a command that a script only tells you to run.

## How a build shows that it had the flag

You can't see it in the program itself. So each build writes the flag down,
right after the Rust version:

| Program | Where | What it says |
|---|---|---|
| rustic-bko | the file `rustic-commit` next to it, the line that starts with `rustc` | `rustc 1.95.0 (...) -C llvm-args=-unroll-runtime=false` |
| bko-backup, bko-mondo | the file `PROGRAM.build` next to it | `rust rustc 1.95.0 (...) -C llvm-args=...` |
| bko-rescue | the file `bko-rescue.built` next to it | `rust=rustc 1.95.0 (...) -C llvm-args=...` |
| bko-holt | the build's `info.json`, `"rustc"`; HoltTest2 copies it to its `BUILD-INFO` | the same text |
| bko-holt for ARM Linux | the file `bko-holt.build` next to it | `rust rustc 1.95.0 (...) -C llvm-args=...` |

If a record doesn't name the flag, treat the build as one without it.

Five scripts check this:

- `stick/build-round.sh` reads the line `RUSTFLAGS for TARGET: ...` that the
  rustic fork's `build-backotter.sh` prints from 0.12.0+backotter.19 on. If
  the line is missing, or doesn't have the flag, the build counts as failed.
- `stick/bko-bin-install.sh` refuses a set of programs in which a rustic-bko
  has no such record. To go back to an older set on purpose, set
  `BKO_ALLOW_NO_UNROLL_FIX=1`. It then installs the set and prints a warning.
  The set of today, `rel22`, needs that. (It also needs
  `BKO_ALLOW_FAST_PROFILE=1`, as before.)
- `stick/img-refresh-rescue.sh` refuses a bko-rescue whose record doesn't name
  the flag.
- `stick/img-refresh-holt.sh` does the same for bko-holt and bko-mondo.
- `stick/img-refresh-backup.sh` does the same for bko-backup. It doesn't look
  at the bko-holt and rustic-bko that it puts next to it: the scripts above
  checked those when they came in.

These three take the same `BKO_ALLOW_NO_UNROLL_FIX=1`, with a warning. They
refuse every build from before the flag, also one that is good, such as
bko-rescue for illumos (Rust 1.100.1): build it again. They check only what
comes in. A program that is in a set already stays there.

To check a build while it runs, use `cargo build -v`. Each `rustc` line with
`--target` must show the flag.

## Programs from before the flag

All programs in use on 2026-12-28 were built without the flag. No fault was
seen in any of them.

**Build these again. Their Rust goes wrong in our tests:**

1. **rustic-bko for DragonFly.** It has the most risk: it is a full "lto=fat"
   build, like the example.
2. **bko-rescue** for FreeBSD, NetBSD, OpenBSD and DragonFly. These are
   "lto=fat" builds too.
3. **rustic-bko** for FreeBSD, NetBSD, OpenBSD and illumos, and OmniOS's copy
   of the last one. These are "FAST" builds, so they are less exposed.
4. **The rescue images** that hold any of these.

**These can wait for their next normal build.** Rust 1.94.1 built them, which
has the faulty code but never went wrong in our tests: bko-holt, bko-backup
and bko-mondo; bko-rescue for Linux and Haiku; rustic-bko for Linux and Haiku.

**This one is good:** bko-rescue for illumos. Rust 1.100.1 built it.

Don't go back to `bko-bin.prev-20261227`: its rustic-bko programs for the BSDs
and illumos are full "lto=fat" builds without the flag.

## Traps

- **"1.100 or newer is safe" is not true for a nightly.** nightly-2026-10-31
  calls itself 1.101.0 and has the fault. Look at its LLVM version.
- **An operating system can build Rust with another LLVM.** NetBSD's 1.96.1 has
  LLVM 21.1.8, not 22.1.2. An older LLVM doesn't help: the example goes wrong
  there too.
- **"The example is right, so this Rust is good" is not true.** 1.94.1 and
  1.95.0 show that.
- **Don't put the flag in a cargo config file.** Cargo ignores `rustflags` in
  `config.toml` as soon as the variable `RUSTFLAGS` is set.
- **`CARGO_ENCODED_RUSTFLAGS` beats `RUSTFLAGS`**, even when it is empty. Our
  scripts that build on a host clear it, and the fork's script refuses to run
  with it. A build in a guest doesn't get the host's variable. If you type a
  build command yourself, check that your shell doesn't have it.
- **The value has a space in it.** In a guest the command goes through another
  shell, which can be csh. Keep the single quotes:
  `env RUSTFLAGS='$UNROLL_FIX' cargo build`.
- **If you set other flags, put them in the same variable.** A second
  `RUSTFLAGS=` replaces the first. The static Linux builds have
  `-C target-feature=+crt-static` in it too, and holt-cross.sh has
  `--remap-path-prefix`.
- **The flag reaches most of Rust's standard library, but not all.** The
  library comes ready made. But in an "lto=fat" build its code is finished
  inside our build, so it gets the flag too. We tested this on Linux with 1.95.0
  and nightly-2026-10-31, on a small program: without the flag, the library's
  functions had 29 and 15 pieces of code for left-over rounds. With the flag
  they had none. Two cases stay without the flag:
  - A "FAST" build doesn't do this, so there the library's ready-made code
    stays as it is.
  - One small part, `compiler_builtins`, is never finished inside our build.
    (This is how Rust works, as far as we know; we did not test it.)

  The builds that make the library themselves give the flag to all of it:
  DragonFly's rustic-bko, and holt-cross.sh for OpenBSD and DragonFly.
- **The flag doesn't reach C code** (zstd, ring, the system's C library),
  because a C compiler makes it. For DragonFly's rustic-bko that is clang, and
  which version depends on the build host (see "What we don't know"). Build
  scripts and macros don't get it either when there is a `--target`; they run
  only during the build and aren't shipped.
- **HoltTest2 looks for a ready-made bko-holt by its source code only.** A
  build of the same source without the flag looks the same to it, and it would
  use that one. So this change must be in place before the first HoltTest2 run
  with Rust 1.95.0. `img-refresh-holt.sh` refuses such a build later, but the
  tests have then run on it.
- **The flag changes the program's bytes.** A check that compares bytes with an
  older build will differ. The cross-built bko-holt must pass its comparison
  with a native build (E2) again.

## How to remove the flag

To have Claude look at it, give it this prompt:

```
Remove the workaround for Rust issue 164297 (-C llvm-args=-unroll-runtime=false), if it is safe. Read docs/rust-fault-164297.md first, then find every use with git grep -E "164297|unroll-runtime" in backotter and the rustic fork. On each builder, run rustc -vV. Only LLVM 23.1.5 or newer is safe; ignore the Rust version number and a passing example. Tell me which builders still block it, and the cheapest way out, such as building with Rust 1.101 while 1.95 stays the minimum. Check OpenBSD separately. Change nothing until I agree.
```

Removing it is safe only when **every** builder in the table has a compiler
without the fault. One that is left behind makes the risk come back, and
nothing tells you.

**Step 1. Look at each builder.** Run `rustc -vV` there, with the Rust that the
script uses, and read the line `LLVM version`. **23.1.5 or newer is good.
Anything older has the fault, or we didn't look: keep the flag.**

| Builder | What must be true |
|---|---|
| Linux, and holt-cross.sh for FreeBSD, NetBSD, illumos and DragonFly | the version that we pin is 1.100.0 or newer |
| holt-cross.sh for OpenBSD | the version that we pin is 1.101.0 or newer (step 3 says why) |
| FreeBSD, NetBSD, DragonFly and OmniOS r58 guests | their package of Rust has LLVM 23.1.5 or newer |
| OpenBSD guest | the same, and its Rust is 1.101.0 or newer (step 3) |
| DragonFly's rustic-bko | `stick/dragonfly/build-rustic.sh` names a newer nightly, with LLVM 23.1.5 or newer |
| Haiku guest | HaikuPorts has a Rust with LLVM 23.1.5 or newer. Today its newest is 1.94.1, so Haiku will probably be the last |
| OmniOS r60 guest | nothing: 1.100.1 is good |

**Step 2. Know the difference between two versions.** They don't have to be the
same:

- *The minimum* is the oldest Rust that can build our source: 1.95, the
  `rust-version` in each `Cargo.toml`.
- *The compiler that we build with* is the one named in the scripts
  (`HOLT_RUST_TOOLCHAIN`, `BKO_RUST_TOOLCHAIN`): 1.95.0 today.

To remove the flag you raise only the second. The minimum can stay at 1.95. But
then a separate check must build the source with 1.95 too, or a newer feature
can slip in. Which Rust we use is the user's decision (CLAUDE.md, "Rust
version"). Note that someone who builds with the minimum still needs the flag:
keep it in the two README files as long as the minimum is below 1.100.

**Step 3. Mind OpenBSD.** Newer Rust has a different fault there. A program
asks the system for its own path with `std::env::current_exe()`, and bko-holt
does this in many places:

| Rust | `current_exe()` on OpenBSD |
|---|---|
| 1.94.1 to 1.98.1 | good |
| 1.99.1, 1.100.1, nightly-2026-10-31 | **the program stops with an error** |
| 1.101.0 | written anew; it needs the function `getexecpath` in OpenBSD's C library |

So 1.100.1 is no good for OpenBSD, and the first version that can be free of
both faults there is 1.101.0. OpenBSD 8.0's C library has `getexecpath` (we
looked in the copy that holt-cross.sh uses). We have not run a program built
with 1.101.0 on OpenBSD.

Sources: Rust's source at those versions (we read it on 2026-12-28; the change
came with Rust pull request 158183, and 163393 rewrote it). We met the fault
ourselves: 184 bko-holt tests failed with the nightly
(`docs/design/img-speed.md`, "The toolchain", and the comment at the top of
`testvm/holttest1d/holt-cross.sh`).

**Step 4. Test the new compiler.** Build the example above with
`-C opt-level=3 -C lto=fat` on each builder, without the flag. It must print 1
for `./example 1` and 3 for `./example 2`. A wrong answer means: stop. A right
answer alone is not enough, because 1.95.0 gives it too: step 1 decides.

**Step 5. Take the flag out.** `git grep 164297` finds every place in this
repository. Do the same in the rustic fork. In each place:

1. Remove `UNROLL_FIX` and its comment, and its use in `RUSTFLAGS` and in the
   Rust version text.
2. In `stick/build-round.sh`, remove `built_flags`. In
   `stick/bko-bin-install.sh`, remove the check and `BKO_ALLOW_NO_UNROLL_FIX`.
   In the three `stick/img-refresh-*.sh`, remove `flagged` and its calls.
3. Remove `testvm/test2/tests/test_rust_164297.py`, and change the other tests
   that name it (`git grep 164297` finds them too).
4. In the fork, change `build-backotter.sh` and `BACKOTTER.md`.
5. Remove the line in `CLAUDE.md`. Keep this file, and write at its top when
   and why the flag went.

**Step 6. Build everything again**, and run the tests that a new compiler
needs.

You can also take the flag out for some builders only. We advise against it:
the rule "every build has it" is easy to check, and the flag costs nothing that
we could measure.

## What we don't know

- Whether Rust 1.94.1 or 1.95.0 can ever make a wrong program because of this.
  We found no case, but we can't prove that there is none.
- Whether a program that we shipped is damaged. We searched only programs
  that we built ourselves for Linux with 1.94.1 and 1.95.0. We did not search
  the shipped programs for the BSDs and illumos.
- How ARM behaves. All tests ran on x86-64.
- Whether the C code in our programs is damaged. A C compiler that uses LLVM
  has the same faulty step, and the flag doesn't reach it. DragonFly's zstd is
  built by such a compiler, clang. Which version depends on the build host:
  `stick/dragonfly/build-rustic.sh` takes the newest clang there, or fetches
  one that fits the newest LLVM library there. The DragonFly rustic-bko in
  `rel22` has clang 22.1.8. LLVM 19 and LLVM 22 both have the fault. FreeBSD
  and OpenBSD use clang too; we did not look at theirs. We don't know whether
  zstd's code is hit. gcc doesn't use LLVM.
- How old the fault is. LLVM 19 has it; we did not look further back.
- Whether the flag costs speed on other systems than Linux.
