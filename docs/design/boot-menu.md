# A shorter boot menu for the Linux rescue image

Status: spec, approved by the user 2026-12-11 with every recommendation (OQ1-OQ4); B2 built (f8bba166) and later steps since. 2026-12-15: "Other Options and the low-RAM entries" approved by the user with every recommendation (LO1-LO4); the user said "proceed" 2026-12-15: LR1-LR6 built and tested (LR6: a `--test` image from main 91b6ac3d passed all 21 Linux boot modes, and Bazzite restored in the low-RAM mode at 2 and 1.5 GiB); LR7 (the image round from Bigfoot, the A100) is left for the user. Later on 2026-12-15, "Automatic low-RAM mode" (the user): the top two switch to low-RAM mode by themselves under 2.5 GiB, the low-RAM entries, the hint and Advanced are gone, and Other Options holds Advanced's entries; built (AL1-AL4) and tested (AL5, "AL5 results": a `--test` image from main 0e8ceca3, at the 3.0 GiB edge, passed all 23 Linux boot modes, uefi-default-restore-2g and -4g among them, and Bazzite restored from the top "Restore this PC" at 2 GiB, which switched to low-RAM mode by itself). Later on 2026-12-15 the user moved the edge to 3.0 GiB of `MemTotal`, with the official minimum of 3.5 GiB installed (rescue-ram.md): "The edge" in that section. 2026-12-20, from the branch `plymouth` (plymouth.md, approved; built, in no image yet): on amd64 the menu is drawn with BackOtter's GRUB theme, the screen entries boot quiet with the Plymouth splash, and the other entries boot BIOS in VGA text ("Splash words and video mode per entry", after "The menu now"); `boot.env` may say `bko_menu=text` for the plain menu ("Headless boxes", item 4).
The user proposed this on 2026-12-11 "for discussion"; their answers so far are
under Decisions. Linux image only (amd64 and arm64, both from `stick/make-img.sh`).
The other six platforms keep their own loaders and menus.

## Today

`make-img.sh` writes up to nine BackOtter entries, then the stock firmware entries:

| # | Title | id | Kernel extras |
|---|-------|----|---------------|
| 0 | BackOtter rescue | `bko-rescue` | none (the default, 10 s) |
| 1 | BackOtter rescue (run from RAM) | `bko-rescue-toram` | `toram` |
| 2 | BackOtter rescue (safe graphics) | `bko-rescue-nomodeset` | `nomodeset` |
| 3 | BackOtter rescue (serial console ttyS0) | `bko-rescue-serial` | `console=tty0 console=ttyS0,115200n8` |
| 4 | BackOtter rescue (run from RAM, serial console) | `bko-rescue-toram-serial` | both |
| 5 | Back up this PC to this stick | `bko-backup` | `bko.stick-backup` |
| 6 | the same, serial | `bko-backup-serial` | |
| 7 | Restore this PC from this stick | `bko-restore` | `bko.stick-restore`, only if p4 has `restorable.json` |
| 8 | the same, serial | `bko-restore-serial` | |

GRUB's menu appears only on the screen. A box with no screen boots entry 0
after 10 s, and entry 0 doesn't put the console on the serial line, so a
serial-only box shows nothing until someone picks entry 3 blind. `--test`
images default to entry 3.

## The new menu

(B2's menu, as approved 2026-12-11. Since LR3 the third top item is Other
Options..., which holds Advanced...; "Something else..." is folded into
Advanced: see "Other Options and the low-RAM entries" below for the menu as
built.)

Top level (GRUB waits for a key; no timeout):

```
Restore this PC
Back up this PC
Advanced...
```

**Advanced...** (submenu, id `advanced`); everything here runs from the stick:

```
Restore this PC (serial console ttyS0)
Back up this PC (serial console ttyS0)
Restore this PC
Back up this PC
BackOtter menu
BackOtter menu (safe graphics)
Reboot
Something else...
```

**Something else...** (submenu inside Advanced, id `more`):

```
BackOtter menu (serial console ttyS0)
BackOtter menu (run from RAM)
BackOtter menu (run from RAM, serial console ttyS0)
UEFI firmware settings          (UEFI only: GRUB's fwsetup)
the stock firmware entries      (as today: "Boot from next volume" and the like)
```

"BackOtter menu" is today's console menu (Shell, Allow remote access, Reboot,
Power off, Back up, Restore), and bko-rescue's TUI since RT13 (rescue-tui.md,
"What RT13 built"; the menu stays reachable from it, and the titles are
unchanged). The shell
stays the console's item 1, not a GRUB entry. "Reboot" is GRUB's own `reboot`,
with no Linux boot. On arm64 the serial name is `ttyAMA0`, as today.

### The top two items

- Both boot with `toram`. casper already falls back to the stick when the
  copy doesn't fit (`toram` needs about 850 MiB free; tested in a 1.5 GB
  guest). The console says which happened: "Running from RAM: you may
  unplug the stick once it says so" or "Not enough RAM to copy the stick:
  running from it; leave it plugged in". This reverses rescue-ram.md's Q1
  ("run from RAM is never the default"); the copy costs 10-60 s at boot.
- **Restore this PC** (`bko.restore`) looks for backups on this stick and on
  every other disk that has a BackOtter backup partition (the
  `backotter-backup.json` that bko-stick-backup writes; mybig512 has one).
  It lists what it finds, this stick's first, and restores the one the person
  picks, with today's password and `ERASE` steps. It is always shown. If it
  finds no backup it says "No backups found on this stick or any other disk.
  Plug in the disk that holds one and press Enter, or m for the menu". Under
  toram the person may pull the stick and plug in the backup disk at that
  prompt (rescue-ram.md's A100 check did this by hand).
- **Back up this PC** is today's `bko.stick-backup`, run from RAM, so it
  doesn't read the squashfs from the stick it's writing.
- Neither starts writing without the person: the GRUB pick is not consent;
  the password and `YES` / `ERASE` are (unchanged).

### Headless boxes

1. **GRUB on serial too.** Before the menu:
   `if serial --unit=0 --speed=115200; then terminal_input console serial; terminal_output console serial; fi`.
   A person on a serial cable sees the same menu and arrows into Advanced for
   the serial entries. On a machine with no COM port the test fails and GRUB
   stays on the screen. Its keys stop the countdown, as the keyboard's do,
   except on a stick whose `boot.env` default is taken (item 2).
2. **A per-stick boot default** for boxes reached only over the network.
   GRUB reads `/backotter/boot.env` on the config partition (p3, FAT) with
   `load_env --skip-sig --file ($bko_disk,gpt3)/backotter/boot.env bko_default bko_timeout`
   (since the plymouth branch's PL6 also `bko_menu`, item 4).
   `load_env` with a variable list loads only those names, never code. The
   default is applied only when `bko_default` is one of the harmless ids:
   `advanced>bko-rescue`, `advanced>bko-rescue-nomodeset`,
   `advanced>more>bko-rescue-serial`, `advanced>more>bko-rescue-toram` and
   `advanced>more>bko-rescue-toram-serial` (since LR3 the same entries under
   `other>advanced>`, these paths kept as aliases; see "Ids as built" below).
   Otherwise it is ignored and GRUB
   waits as usual: GRUB boots entry 0 for a default it can't find, and entry
   0 is now Restore. Remote access then needs `authorized_keys` on p3, as today.
   A default taken also sets `terminal_input console` (amd64, with item 1's
   serial terminal): keys from the console only, the menu and countdown still
   on serial. In GRUB's menu any key stops the countdown, and a COM port with
   nothing on it can bring a byte: on the A100 (2026-12-16; a 16550A at
   0x3f8, no cable) the menu sat on the default until someone pressed Enter.
   A firmware that reads the port itself (OVMF's TerminalDxe, a BMC's console
   redirection) still hands its keys to GRUB's console. QEMU checks this with
   boot-test.py `--boot-env`, check `boot-env-serial-noise`: boot mode
   `bios-boot-env`, and `uefi-boot-env` with OVMF kept off COM1 ("Serial noise
   under UEFI in QEMU" below). Every image round's Linux boot check and
   ImgTest2's `img:linux` run `bios-boot-env` (user, 2026-12-16);
   `uefi-boot-env` is by hand only.
   `bko-holt stick --boot-default ID [--boot-timeout N]` writes the file (GRUB's
   1024-byte environment block); `--boot-default none` removes it. Absent on
   every image, so a stick never boots anything by itself unless someone asked.
   A default is refused (`boot_env_unread`, exit 1, nothing written) on a stick
   whose image's menu doesn't read the file: its grub.cfg on /cdrom has no
   `load_env` of `backotter/boot.env`, or, run from RAM where /cdrom holds no
   grub.cfg, its marker's `holt_features` lack `stick_boot_default`
   (holt/src/stick/boot.rs, `image_reads_boot_env`).
3. The tests' `bko_entry` hook comes last and wins over both.
4. **The themed menu and firmware redirection** (amd64; plymouth.md, "GRUB
   theme" and OQ16, accepted 2026-12-20; built on branch `plymouth`, PL6).
   On amd64 the menu is drawn by gfxterm with BackOtter's theme. gfxterm
   takes the place of GRUB's `console` output, because both draw on the
   screen. GRUB's own serial terminal (item 1, COM1 at 0x3f8) still gets
   the text menu and countdown. A box that sees GRUB only through its
   firmware's console redirection gets nothing: the firmware copies the EFI
   text console (`ConOut`) to a BMC, COM2 or a PCI UART, and GRUB no longer
   writes `ConOut`. A release image (`timeout=-1`) then waits at a menu
   nobody sees, unless the stick's `boot.env` default boots by itself. QEMU
   showed it with OVMF's copy on COM2 (plymouth.md, PL1a). Boxes on COM1
   keep GRUB's own serial menu. arm64 has no theme, so its menu is as before
   (its serial menu is the firmware's copy, OQ2).

   The way back is `bko_menu=text` in the stick's `boot.env`. GRUB then
   skips the theme and keeps today's outputs (`console`, and with item 1
   `serial`), whatever the default. It is read like the default, only from
   the stick GRUB pinned (`bko_pin`), and works with or without a
   `bko_default`. To set it, mount
   the stick's config partition (partition 3, FAT, label `BACKOTTER`) on a
   Linux system with GRUB's tools and run
   `grub-editenv /mnt/backotter/boot.env set bko_menu=text` (`/mnt` being
   the mount point; `grub2-editenv` on Fedora and its kin). The rescue image
   has `grub-editenv` too, so its own shell will do, on a box with a screen
   or over SSH. That creates the file if it is missing and keeps any
   `bko_default` and `bko_timeout` in it. `grub-editenv ... unset bko_menu`
   puts the theme back. Without GRUB's tools: the file is GRUB's 1024-byte
   environment block, the line `# GRUB Environment Block`, then
   `bko_menu=text`, then `#` to fill 1024 bytes.
   `bko-holt stick --boot-default ID` writes the file anew with only
   `bko_default` and `bko_timeout`, and `--boot-default none` deletes it.
   Either drops `bko_menu`, so set it again afterwards. A `bko-holt stick`
   option for it is a later change (plymouth.md, "Out of scope").
   plymouth.md's by-hand mode `uefi-com2-menu` ("Tests") records both
   outcomes.

## Entry ids

The ids stay as they are wherever the entry means the same thing, so logs, docs
and tests keep their words:

| id | Where | Change |
|----|-------|--------|
| `bko-restore-ram` | top | new: `toram bko.restore` |
| `bko-backup-ram` | top | new: `toram bko.stick-backup` |
| `advanced` | top (submenu) | new |
| `bko-restore-serial`, `bko-restore` | advanced | now `bko.restore` (any disk), always shown |
| `bko-backup-serial`, `bko-backup` | advanced | unchanged |
| `bko-rescue` | advanced | unchanged (title "BackOtter menu") |
| `bko-rescue-nomodeset` | advanced | unchanged |
| `bko-reboot` | advanced | new: GRUB `reboot` |
| `more` | advanced (submenu) | new |
| `bko-rescue-serial`, `bko-rescue-toram`, `bko-rescue-toram-serial` | more | unchanged |
| `bko-fwsetup` | more | new, UEFI only |

GRUB names an entry inside a submenu by its path: `advanced>bko-backup`,
`advanced>more>bko-rescue-serial`. `bko_entry`, `boot.env` and `set default`
all take that form. (Since LR3 the paths are longer and `more` is gone:
"Ids as built", below.)

The restore entries are no longer hidden when the stick holds no backup
(stick-restore-boot.md, "Offered only when the stick holds a backup"): they now
restore from any disk, so they are always useful. `restorable.json` stays: the
chooser uses it to put this stick's backup first. `bko.stick-restore` (stick
only) keeps working for scripts and tests; no GRUB entry uses it.

## The default and the timeout

- Release images: `set timeout=-1`, no default (GRUB highlights the first
  item and waits).
- `--test` images: `set timeout=3`, `set default="advanced>more>bko-rescue-serial"`,
  as today's entry 3 (since LR3 `other>advanced>bko-rescue-serial`).
- `boot.env` (above) may set a harmless default and a timeout.

## Test and harness changes

- **`boot-test.py`**: `toram_patches` finds `set default=N` and patches the
  number with the toram entry's position. Submenus break that. make-img.sh
  instead writes the default line with a fixed 64-byte field
  (`set default="..."` padded with spaces; GRUB ignores trailing spaces), and
  boot-test patches in any id path, such as `advanced>more>bko-rescue-toram`.
  The `--toram` modes keep booting the plain menu from RAM, so their checks
  are unchanged.
- **`boot-modes.sh`**: no mode changes. One new check in every Linux mode:
  the image's menu has the three top items, `timeout=-1` (release) or 3
  (`--test`), and no restore item hidden behind `restorable.json`.
- **New modes**: `uefi-backup-ram` (top "Back up" from RAM, on a stick with
  a spare p4: the backup PASSes while the squashfs comes from RAM),
  `uefi-restore-ram-otherdisk` (top "Restore" from RAM, the stick pulled,
  a second disk with a backup partition plugged in, the chooser finds it,
  the restore PASSes), and `uefi-boot-env` (a `boot.env` naming a harmless
  id boots it after its timeout; one naming `bko-restore-ram` is ignored and
  the menu waits).
- **GRUB on serial**: boot-test reads the serial log already. It checks that
  GRUB's menu text appears there before the kernel starts.
- **`testvm/realworld/stick-backup-qemu.py`** and **`test_arm64_image.py`**:
  `bko_entry` values for advanced entries gain their path
  (`advanced>bko-backup`, `advanced>bko-restore-serial`). The cases that
  check the restore entries are hidden without a backup change to "shown,
  and the chooser says no backups found".
- The image round's Linux boot check and ImgTest2's `img:linux` add
  `uefi-backup-ram` (about 3 minutes), and since 2026-12-16 `bios-boot-env`
  (two short boots, about 2 minutes; "Headless boxes").

### Serial noise under UEFI in QEMU

OVMF as Debian ships it (2025.02) makes COM1 a console of its own: its
PlatformBootManagerLib adds the ISA bridge's COM1 (and COM2) to `ConIn`,
`ConOut` and `ErrOut` at every boot, with no PCD or fw_cfg switch, and its
TerminalDxe relays the port's keys to GRUB's `console`. So noise on COM1
stopped the countdown of the image with the fix as well as of the one without
(Clementi, 2026-12-16: `--boot-env` under `uefi`, both FAIL). What was tried
there, images from 84d4c019 (before) and 90368ee5 (the fix's branch), one
layer, `make-img.sh --test` in the RAM disk:

| OVMF's variables | before the fix | the fix |
|---|---|---|
| as shipped | FAIL (countdown stopped) | FAIL (countdown stopped) |
| `ConIn` alone written, no COM1 | PASS | PASS |
| `ConIn`, `ConOut` and `ErrOut` written, no COM1 | FAIL | PASS |

The variables are written into the guest's copy of `OVMF_VARS_4M.fd` with
`virt-fw-vars --set-json` before QEMU starts, with attributes OVMF never gives
them (non-volatile and boot service, no runtime): edk2's variable driver
refuses to rewrite a variable with other attributes, so OVMF's own update at
boot fails and they stay as written. `ConIn` is the PS/2 keyboard alone,
`ConOut` and `ErrOut` empty: OVMF never connects a terminal to COM1 and never
reads it, as a PC without console redirection (the A100). GRUB's `serial
--unit=0` still finds the UART at 0x3f8. With `ConIn` alone, OVMF's terminal on
COM1 (there for `ConOut`) still drains the port and took the noise before
GRUB on the image without the fix. Ruled out without a run: a second UART
(OVMF adds COM2 to the consoles too, and GRUB's `--unit=0` reads only 0x3f8),
a PCI UART (OVMF adds PCI 16550s to the consoles), PIIX4 as the south bridge
(OVMF's SioBusDxe takes any ISA bridge), and a break (OVMF drops only the byte
read with the break flag, QEMU's NUL; the space after it reaches both).

boot-test.py's `--boot-env` does this for its noise boot under `uefi`
(`QUIET_COM1_VARS`); the second boot, whose `boot.env` is ignored, has OVMF's
variables as shipped. `uefi-boot-env` is not in img-one.sh's modes. Proof
with the committed harness (`boot-modes.sh --no-zoo linux IMG OUT
uefi-boot-env bios-boot-env`, Clementi, 2026-12-16, under `cmp-run.sh
--reserve`): the image from 84d4c019 FAILs both (the countdown stopped at 5 s
after the noise), the fix's PASSes both (65 checks ok, 0 FAIL);
`uefi-boot-env` twice more on each, the same.

## Open questions (recommendations first)

- **OQ1. Is `load_env` in Ubuntu's signed `grubx64.efi` and `grubaa64.efi`,
  and allowed under Secure Boot lockdown?** Recommendation: check first
  (step B1). If not, the per-stick default can't be done in GRUB on SB
  boots. Fall back to a `boot.cfg` that GRUB `source`s only when it exists
  and holds exactly one `set bko_default=` line, checked by `regexp` (no
  other commands run). Ask the user before taking that route.
- **OQ2. Does GRUB's `serial` work on arm64 UEFI?** Recommendation: on arm64
  rely on the firmware's own serial mirroring of the EFI console. Skip the
  `serial` lines there if the module isn't built in.
- **OQ3. Should the console's item 6 also become "Restore this PC" (any
  disk)?** Recommendation: yes, so the menu and GRUB say the same, and always
  shown, for the same reason.
- **OQ4. Should the serial entries be in RAM too?** The user's sketch puts
  them on the stick. Recommendation: keep the sketch. A serial operator who
  wants RAM picks Something else > run from RAM, serial.

## Order of work (after approval; source changes by High-effort Opus subagents)

| Step | What | Where |
|------|------|-------|
| B1 | Check OQ1 and OQ2 in a scratch image under QEMU (UEFI, UEFI+SB, BIOS, arm64) | scratch |
| B2 | The menu, submenus, serial terminal, timeout, fixed-width default line, `boot.env` read | `make-img.sh` |
| B3 | `bko.restore`: the any-disk chooser | `bko-stick-restore`, `bko-stick-lib`, `console` |
| B4 | `bko-holt stick --boot-default` | `holt/src` |
| B5 | Harness: the default patch by id path, the new modes and checks | `boot-test.py`, `boot-modes.sh`, `stick-backup-qemu.py`, `test_arm64_image.py` |
| B6 | Docs: rescue-ram.md Q1 reversed, stick-restore-boot.md's offer rule, stick-config.md's `boot.env`, README.txt on p3 | `docs/design`, `stick/config-partition` |
| B7 | A `--test` image on the farm: all Linux boot modes; then the next image round and the A100 by hand | farm, the user |

## Other Options and the low-RAM entries (proposed 2026-12-15)

Status: approved by the user 2026-12-15 with every recommendation (LO1-LO4); LR1-LR6 built and tested 2026-12-15 (below; LR6 in "LR6 results"), LR7 left for the user. **Superseded in part** the same day by "Automatic low-RAM mode" below: no low-RAM entries, no Advanced, no hint (LR4); what `bko.lowmem` does (LR1, LR2) stays. Follows rescue-ram.md's
"Decided: minimum RAM 3 GiB" (the user, 2026-12-15). The user's sketch: the
top level's third item becomes **Other Options**, which holds the low-RAM
twins of the top two and today's Advanced.

```
Restore this PC
Back up this PC
Other Options...
    Restore this PC (low RAM)
    Back up this PC (low RAM)
    Advanced...
        (today's Advanced, less its two plain Restore/Back up entries)
```

**What "low RAM" means.** Run from the stick (no `toram`: the ~850 MiB RAM copy
is the part zram can't shrink), plus a kernel argument `bko.lowmem` that
bko-stick-restore and bko-stick-backup pass on as:

- **fewer archiver threads** (1-2): rustic-bko's restore peak was 660 MiB with
  2 CPUs and 982 MiB with 8 (rescue-ram.md, measured). There is no knob for this
  today; bko-holt load needs one (an option or environment for the archiver).
  Built (LR1): load's `--archiver-threads N`, else `BKO_ARCHIVER_THREADS=N` in
  bko-holt's environment (0 or empty: no cap, the default). Each archiver step
  runs with `GOMAXPROCS`, `RAYON_NUM_THREADS` and `BKO_ARCHIVER_THREADS` N and,
  on Linux, pinned to N CPUs, which rustic-bko's restore readers (4 a CPU) and
  backup maps count; `luks-headers` and `snapshot-layout` read the variable
  too (load and report-bug's plan take it at the run, not when parsing).
  bko-stick-backup runs rustic-bko itself, so LR2 caps it there by pinning
  (`taskset -c 0-$((N-1))`): rustic-bko's backup maps count the CPUs it is
  pinned to and read none of the variables. On FreeBSD and illumos load
  only sets the variables (no pinning), which leave rustic-bko's restore
  readers as they are; this menu is the Linux image's.
- **bigger zram** (about 100 % of RAM instead of half), set at boot from the
  argument. The archiver's memory compresses about 2.5:1.

The keep-the-stick-in message these entries show replaces the toram message:
"Low-RAM mode: running from this stick; leave it plugged in until the restore
ends."

**Hint on the top two.** When a toram entry boots on a machine with less than
3 GiB installed (`MemTotal` under 2.5 GiB, LO4), the console says so before
anything is written: "This PC has N GiB of RAM; BackOtter needs 3 GiB to run
from RAM. Reboot and choose Other Options > Restore this PC (low RAM), or press
Enter to try anyway." Nothing switches by itself.

**As built (LR2, LR4; 2026-12-15).**
- `bko.lowmem` makes zram0 `min(ram, 8192)` MiB (half of RAM otherwise): a
  drop-in for `systemd-zram-setup@zram0.service` runs
  `/usr/lib/backotter/lowmem-zram` first (`ExecStartPre=-`), which writes
  `/run/systemd/zram-generator.conf.d/90-backotter-lowmem.conf` (zram-size
  only); `zram-generator --setup-device` reads the configuration when the unit
  starts, and a drop-in overrides the main file key by key. A failure leaves
  zram0 at half. `stick/linux/checks.sh`'s zram0 check expects all of RAM on a
  `bko.lowmem` boot.
- bko-stick-backup and bko-stick-restore read `bko.lowmem` themselves
  (bko-stick-lib's `lowmem_cap`, once their log is open, before any archiver
  runs), so a run from the console's menu on that boot is capped too:
  `BKO_ARCHIVER_THREADS`, `GOMAXPROCS` and `RAYON_NUM_THREADS` 2, and the whole
  run pinned to its first 2 CPUs (`taskset -p`), which rustic-bko's restore
  readers and backup maps count. 2, not 1: 2 CPUs is the measured 660 MiB
  point; 1 is unmeasured and slower again. `BKO_ARCHIVER_THREADS` already set
  wins (0: no cap). The log says what was applied.
- The console's line on a `bko.lowmem` boot is the spec's, with "backup" for
  a backup ("...until the backup ends."); on the status screen, "Low-RAM mode:
  running from this stick; leave it plugged in."
- The hint (LR4) is shown by the console before it starts bko-stick-backup or
  bko-stick-restore on a `toram` boot with `MemTotal` under 2.5 GiB (N, its
  `MemTotal` rounded down to a tenth, so at most 2.4), the entry named for the
  run (Back up this PC (low RAM) for a backup). Enter starts the run; r
  reboots, m goes to the menu. The edge was first built at 3 GiB of
  `MemTotal`, which gave the hint to a PC with the official 3 GiB too (its
  `MemTotal` is 170-310 MiB less, rescue-ram.md); the user resolved it
  2026-12-15: 2.5 GiB of `MemTotal` (LO4; `MIN_RAM_KIB` in the console). The
  official minimum stays 3 GiB, and "needs 3 GiB" still means installed.
  (Superseded: the hint is gone, and the automatic low-RAM mode's edge is
  3.0 GiB of `MemTotal`, the official minimum 3.5 GiB installed; "Automatic
  low-RAM mode", "The edge".)

**Support.** Below 3 GiB nothing is promised. The low-RAM entries are what to
try; measured (LR6, below): Bazzite (1.1 M files) in low-RAM mode at 2 GiB with
600 MiB to spare and at 1.5 GiB with 215 MiB.

**LR6 results (2026-12-15).** A `--test` image built on Cinqcent from main
91b6ac3d (LR1-LR5 and the merge after them),
`backotter-live-linux-dev.20261215.91b6ac3-amd64.img` (sha256 3667e71d...), with
a bko-holt built from the same commit by `build-holt.sh linux` (not promoted;
rustic-bko 0.12.0+backotter.8 and bko-rescue from Cinqcent's bko-bin and
rescue-bin). Its menu passed menu-top, menu-timeout, menu-restore, menu-lowmem
and menu-paths. Not an image round: nothing promoted, published or pinned.
LR6 tested the menu and low-RAM mode as committed at 91b6ac3d; the 3.5 GiB
minimum (rescue-ram.md, set later the same day) and any change made for it
came after.

- **Boot modes** (`stick/boot-modes.sh`, width 1 on Czerny and Cage, the zoo
  attached to all but uefi-backup-ram and uefi-restore-ram-otherdisk, which
  never have it): all 21 Linux modes PASS, 0 failed checks, ro-boot-zoo ok: bios,
  uefi, uefi-secureboot, cdrom, cdrom-uefi, bios-2stick, uefi-2stick,
  uefi-secureboot-2stick, uefi-2stick-oldmenu, the three toram, the three
  toram-lowmem, the three toram-repo, uefi-backup-ram,
  uefi-restore-ram-otherdisk and uefi-boot-env (LR5's alias boot). LR5 added no
  mode; menu-lowmem is checked on every Linux mode.
- **Bazzite in low-RAM mode** (`testvm/restmem/inimage.sh --lowmem`, added for
  this: the serial entry booted from the stick with `bko.lowmem`, load under
  the image's own `lowmem_cap`; the A100's backup read from the REST server
  read-only; Clementi, 2 CPUs; rescue-ram.md's measured table):

  | RAM | result | wall | tree anon peak | tree RSS peak | lowest available | zram: stored, held | zram0 | archiver |
  |---|---|---|---|---|---|---|---|---|
  | 2 GiB | PASS | 277 s | 769 MiB | 730 MiB | 600 MiB | 194, 127 MiB | 1,875 MiB (all of MemTotal) | 2 threads by the cap, CPUs 0-1, at most 13 OS threads |
  | 1.5 GiB | PASS | 291 s | 545 MiB | 630 MiB | 215 MiB | 225, 141 MiB | 1,371 MiB (all of MemTotal) | the same |

  With 2 CPUs the cap pins nothing (lowmem_cap: "no more than 2 CPU(s)"), so
  these rows show the stick boot and the bigger zram; the cap's own saving
  (982 MiB anon with 8 CPUs against 660 with 2, rescue-ram.md) shows only on
  machines with more CPUs.
- **Not covered by LR6:** the under-3-GiB hint (LR4) on a toram boot, which no
  boot mode starts (the toram modes boot the serial menu entry, not
  `bko.restore`); and real hardware (LR7). (The hint is gone since "Automatic
  low-RAM mode"; its boot modes, uefi-default-restore-2g and -4g, boot the top
  entry itself.)

### Ids

| id | Where | Change |
|----|-------|--------|
| `other` | top (submenu) | new, title "Other Options..." |
| `bko-restore`, `bko-backup` | other | moved from advanced; titles gain "(low RAM)"; kernel extras gain `bko.lowmem` |
| `advanced` | other (submenu) | moved; loses `bko-restore` and `bko-backup` |
| everything under `advanced` | `other>advanced>...` | unchanged ids, longer path |

`boot.env`'s harmless list, the `--test` default
(`other>advanced>more>bko-rescue-serial`), `bko-holt stick --boot-default` and
the harness's `bko_entry` paths take the new paths. The old `advanced>...` paths
stay accepted as aliases in `boot.env` (a stick written before keeps booting its
default).

### Ids as built (LR3, LR5; 2026-12-15)

LO2 folds Something else (`more`) into Advanced, so nothing is three levels
down and the `--test` default is `other>advanced>bko-rescue-serial`, not the
`other>advanced>more>...` above. The menu `stick/make-img.sh` writes:

```
Restore this PC                     bko-restore-ram          toram bko.restore
Back up this PC                     bko-backup-ram           toram bko.stick-backup
Other Options...                    other
    Restore this PC (low RAM)       other>bko-restore        bko.restore bko.lowmem
    Back up this PC (low RAM)       other>bko-backup         bko.stick-backup bko.lowmem
    Advanced...                     other>advanced
        Restore this PC (serial console ttyS0)        ...>bko-restore-serial        bko.restore
        Back up this PC (serial console ttyS0)        ...>bko-backup-serial         bko.stick-backup
        BackOtter menu                                ...>bko-rescue
        BackOtter menu (safe graphics)                ...>bko-rescue-nomodeset      nomodeset
        BackOtter menu (serial console ttyS0)         ...>bko-rescue-serial
        BackOtter menu (run from RAM)                 ...>bko-rescue-toram          toram
        BackOtter menu (run from RAM, serial console) ...>bko-rescue-toram-serial   toram
        Reboot                                        ...>bko-reboot                (GRUB reboot)
        UEFI firmware settings                        ...>bko-fwsetup               (UEFI only)
        the stock firmware entries
```

(`...>` is `other>advanced>`; ttyAMA0 on arm64. The serial twins get no
`bko.lowmem`, LO3.)

- **`boot.env`**: GRUB takes `other>advanced>bko-rescue`, `-nomodeset`,
  `-serial`, `-toram` and `-toram-serial`. The old paths `advanced>bko-rescue`,
  `advanced>bko-rescue-nomodeset`, `advanced>more>bko-rescue-serial`,
  `advanced>more>bko-rescue-toram` and `advanced>more>bko-rescue-toram-serial`
  are aliases: `regexp --set=1:bko_leaf` makes each `other>advanced>` plus its
  id before the harmless check. Nothing else is an alias (no
  `other>advanced>more>...`, no `advanced>bko-rescue-serial`).
- **`bko-holt stick --boot-default`** (holt/src/stick/boot.rs) takes the five
  new paths and the five aliases and writes the id as given. An alias boots on
  every menu that reads `boot.env`; a new path only on one from LR3 on. So
  when the stick's grub.cfg is on /cdrom and lacks the new paths' regexp, a new
  path is refused (`boot_env_unread`, exit 1) with the alias to give instead.
  Run from RAM (no grub.cfg) only the marker's `stick_boot_default` is
  checked, as before: no marker field says whether the menu has Other
  Options, so a new path on a stick from between B2 and LR3, run from RAM, is
  written and then ignored at boot. bs1-to-stick keeps its alias,
  `advanced>bko-rescue`, which boots on both menus.
- **`--test` default**: `other>advanced>bko-rescue-serial` in the same 64-byte
  field.
- **Harness**: boot-test.py's `TORAM_PATH` is `other>advanced>bko-rescue-toram-serial`,
  `TOP_ITEMS` ends with Other Options..., `HARNESS_PATHS` has the new paths
  (with `other>bko-restore` and `other>bko-backup`), and a new check,
  `menu-lowmem`, wants `bko.lowmem` on the low-RAM pair (from the stick, not
  toram) and on no other entry. `--boot-env`'s first boot names the alias
  `advanced>more>bko-rescue-serial`, so uefi-boot-env proves the alias in
  GRUB. stick-backup-qemu.py's `bko_entry` paths are
  `other>advanced>bko-backup-serial`, `-restore-serial` and `-rescue-serial`;
  `bko_entry` takes no aliases. An image from before LR3 fails the new
  menu checks, as a B2 image failed B5's.

### Open questions (all answered as recommended, the user 2026-12-15)

- **LO1. Order of the top two.** The user's sketch lists Back up first; D1 put
  Restore first. Recommendation: keep Restore first (the person who boots a
  rescue stick most often needs it), unless the user prefers Back up first.
- **LO2. Flatten "Something else..." into Advanced?** Advanced is now two
  levels down, Something else three. Recommendation: yes; with Restore and Back
  up gone Advanced has room (serial twins, BackOtter menu, safe graphics,
  Reboot, run-from-RAM menus, firmware settings, stock entries), and the
  `more>` ids keep working as aliases.
- **LO3. Do the serial restore/backup twins get `bko.lowmem`?** They already
  run from the stick. Recommendation: no; the cap only slows them on machines
  with RAM to spare.
- **LO4. Hint threshold.** Recommendation: 3 GiB of `MemTotal` (the official
  minimum), not "available", so it is the same on every boot. Answer (the
  user, 2026-12-15): `MemTotal`, but 2.5 GiB (2,621,440 KiB), so a PC with
  3 GiB installed (`MemTotal` 170-310 MiB less) gets no hint; the official
  minimum stays 3 GiB. Later the same day (the user): the official minimum is
  3.5 GiB installed (rescue-ram.md), and the edge, now the automatic low-RAM
  mode's, is 3.0 GiB of `MemTotal` (3,145,728 KiB), so a 3 GiB PC runs from
  the stick ("Automatic low-RAM mode", "The edge").

### Order of work (after approval; source changes by High-effort Opus subagents)

| Step | What | Where |
|------|------|-------|
| LR1 | The archiver thread cap in load, off by default (built 2026-12-15: `--archiver-threads N`, else `BKO_ARCHIVER_THREADS`; `holt/src/load/archcap.rs`) | `holt/src` |
| LR2 | `bko.lowmem`: thread cap and zram size (built 2026-12-15, "As built (LR2, LR4)") | `bko-stick-restore`, `bko-stick-backup`, `stick/layer` (zram-generator) |
| LR3 | The menu: Other Options, the two low-RAM entries, Advanced moved (and LO2) (built 2026-12-15, "Ids as built") | `make-img.sh` |
| LR4 | The under-3-GiB hint on the toram entries (built 2026-12-15; edge `MemTotal` < 2.5 GiB, LO4) | `bko-stick-lib`, `console` |
| LR5 | Paths and aliases: `boot.env`, `--boot-default`, harness `bko_entry` (built 2026-12-15, "Ids as built") | `holt/src/stick`, `boot-test.py`, `stick-backup-qemu.py`, `test_arm64_image.py` |
| LR6 | A `--test` image: all Linux boot modes, plus Bazzite low-RAM at 2 GiB and 1.5 GiB (`testvm/restmem/inimage.sh`) (done 2026-12-15: 21/21 modes PASS, both Bazzite restores PASS, "LR6 results") | farm |
| LR7 | The next image round (Bigfoot) and the A100 by hand (left for the user) | Bigfoot, the user |

## Automatic low-RAM mode (the user, 2026-12-15)

Status: asked for by the user 2026-12-15, after LR6, and built the same day
(AL1-AL4 below), and tested on the farm the same day at the 3.0 GiB edge (AL5:
"AL5 results"). It replaces the low-RAM entries, the hint (LR4) and Advanced,
above. The user: "The default entry should switch to low-RAM is <2.5 GiB.
Please remove the 'low RAM' entries from the GRUB submenu, unless you can
think of a compelling reason to keep them."

**The edge (the user, later on 2026-12-15).** 3.0 GiB of `MemTotal`
(3,145,728 KiB), first built at 2.5 GiB (2,621,440 KiB, LO4's), with the
official minimum of 3.5 GiB installed (rescue-ram.md, "Decided"). A PC with
3 GiB installed reports about 2.7-2.85 GiB of `MemTotal` and switches to
low-RAM mode; one with 4 GiB reports about 3.3 GiB or more, even with 512 MiB
taken by integrated graphics, and still copies to RAM. (Below the 3.5 GiB
minimum nothing is promised; low-RAM mode is what there is to try.)

**What happens.** "Restore this PC" and "Back up this PC" boot with
`toram bko.lowmem=auto`. In the initrd, before the RAM copy, casper's
`copy_live_to` (make-img.sh's patch, the `ours_size` part) reads `MemTotal`:
under 3,145,728 KiB (3.0 GiB, "The edge") it copies nothing, writes the
`MemTotal` in KiB to `/run/backotter-lowmem` (initramfs-tools moves /run into
the running system), logs "BackOtter: Nk of RAM, under 3.0 GiB: low-RAM mode,
running from the stick (no copy to RAM)" and returns as when the copy doesn't
fit, so casper goes on from the stick. At 3.0 GiB or more it copies as before,
and casper's own "doesn't fit" fall-back stays (it leaves no mark, so no
low-RAM mode: the old "Not enough RAM to copy the stick" line).

The mark switches on all of `bko.lowmem`'s settings (LR2):
- bko-stick-lib's `lowmem_mode` (one function, used by `lowmem_cap`) answers
  `bko.lowmem` when that is on the command line, else "automatic: under 3.0
  GiB of RAM" when the mark exists; bko-stick-backup and bko-stick-restore
  then cap the archiver at 2 threads and pin the run to 2 CPUs, the log naming
  the reason.
- `lowmem-zram` (zram0 `min(ram, 8192)` MiB) takes the mark as it takes
  `bko.lowmem`; checks.sh's zram0 check expects all of RAM for either.
- The console's line: "This PC has N GiB of RAM: running from this stick in
  low-RAM mode; leave it plugged in until the restore ends." ("until the
  backup ends" for a backup; on the status screen, "leave it plugged in."),
  N being `MemTotal` rounded down to a tenth, so at most 2.9. `bko.lowmem`
  given by hand keeps its own line ("Low-RAM mode: running from this stick;
  ...").
- No hint, and nothing waits for Enter: the run starts straight after the line.

`bko.lowmem=auto` is on the top two only. Other Options' "BackOtter menu (run
from RAM)" entries keep plain `toram`: chosen by hand, they copy whenever the
copy fits (and the `*-toram-lowmem` boot modes keep testing casper's own
fall-back through them). `bko.lowmem` stays a kernel argument and is on no
entry: low-RAM mode on a bigger PC is GRUB's `e` on "Restore this PC" or "Back
up this PC" with `bko.lowmem` added to the `linux` line. `bko.lowmem` means from
the stick (LR2), so the initrd's `copy_live_to` skips the RAM copy for it too,
`toram` or not, and leaves no mark (the system reads the argument; the console
shows `bko.lowmem`'s own line). A serial twin edited the same way runs from the
stick as well, but on the serial console, not the screen.

**The menu now.**

```
Restore this PC                     bko-restore-ram     toram bko.lowmem=auto bko.restore
Back up this PC                     bko-backup-ram      toram bko.lowmem=auto bko.stick-backup
Other Options...                    other
    Restore this PC (serial console ttyS0)            other>bko-restore-serial        bko.restore
    Back up this PC (serial console ttyS0)            other>bko-backup-serial         bko.stick-backup
    BackOtter menu                                    other>bko-rescue
    BackOtter menu (safe graphics)                    other>bko-rescue-nomodeset      nomodeset
    BackOtter menu (serial console ttyS0)             other>bko-rescue-serial
    BackOtter menu (run from RAM)                     other>bko-rescue-toram          toram
    BackOtter menu (run from RAM, serial console)     other>bko-rescue-toram-serial   toram
    BackOtter rescue (dry run)                        other>bko-rescue-dry-run        bko.dry-run
    Reboot                                            other>bko-reboot                (GRUB reboot)
    UEFI firmware settings                            other>bko-fwsetup               (UEFI only)
    the stock firmware entries
```

(The dry run's entry since RT13: the console runs `bko-rescue --dry-run`;
rescue-tui.md, "Dry run" and "What RT13 built".  It isn't one of `boot.env`'s
harmless defaults.  ttyAMA0 on arm64. On a `--test` image the top two also carry
`console=tty0 console=ttyS0,115200n8` (ttyAMA0 on arm64), so boot-test can
boot them; a release image's top two have no `console=`.)

**Splash words and video mode per entry** (branch `plymouth`, PL5 and PL6;
plymouth.md, "Kernel line per entry"). On amd64 each entry is either a
screen entry or a text entry. A screen entry has no `console=` and no
`nomodeset`. It keeps GRUB's video mode (`gfxpayload=keep`), so under BIOS
too the kernel gets GRUB's VBE framebuffer, and it adds `SCREEN` after its
own words: `quiet splash loglevel=3 systemd.show_status=true
plymouth.splash=bko plymouth.use-simpledrm=2`, a quiet boot behind
BackOtter's Plymouth splash. A text entry sets `gfxpayload=text` under BIOS
(VGA text, as before the themed menu) and `keep` under UEFI, and adds no
words. make-img.sh stops the build if an entry does not fit its kind. Every
entry also has `$bko_test_args` after `$bko_media`; it is empty on every
image and only the QEMU tests set it.

| Entry | id | Kind | Added words |
|---|---|---|---|
| Restore this PC, Back up this PC (release image) | `bko-restore-ram`, `bko-backup-ram` | screen | `SCREEN` |
| the same on a `--test` image (their console is the serial line) | the same | text | none |
| Restore / Back up this PC (serial console) | `other>bko-restore-serial`, `other>bko-backup-serial` | text | none |
| BackOtter menu | `other>bko-rescue` | screen | `SCREEN` |
| BackOtter menu (safe graphics) | `other>bko-rescue-nomodeset` | text | none: the plain text boot |
| BackOtter menu (serial console) | `other>bko-rescue-serial` | text | none |
| BackOtter menu (run from RAM) | `other>bko-rescue-toram` | screen | `SCREEN` |
| BackOtter menu (run from RAM, serial console) | `other>bko-rescue-toram-serial` | text | none |
| BackOtter rescue (dry run) | `other>bko-rescue-dry-run` | screen | `SCREEN` |

arm64 has no theme. All its entries keep `gfxpayload=keep` and get no
`SCREEN` until an arm64 QEMU run shows the splash (plymouth.md, PL1c and
OQ13), because its SPCR serial console would force plymouth to text.

**Why not keep a from-the-stick entry.** One reason was weighed: a very large
backup (about 3.2 M files) on a PC of 3.0-3.5 GiB of `MemTotal`, where the
toram copy plus the restore may not fit (rescue-ram.md estimates about 3.5 GiB
toram for 3 M files) and the automatic switch, at 3.0 GiB (first 2.5), doesn't
happen. That is a rare
case, and GRUB's `e` on a top entry plus `bko.lowmem` (no RAM copy, 2
archiver threads, zram all of RAM) still covers it, so the user's choice
stands: the entries are removed.

**Ids.**

| id | Where | Change |
|----|-------|--------|
| `bko-restore-ram`, `bko-backup-ram` | top | kernel extras gain `bko.lowmem=auto` |
| `other>bko-restore`, `other>bko-backup` | (gone) | the low-RAM entries, removed |
| `other>advanced` | (gone) | its entries now directly in `other` |
| `other>advanced>X` | `other>X` | shorter path, same id |

- **`boot.env`**: GRUB takes `other>bko-rescue`, `-nomodeset`, `-serial`,
  `-toram` and `-toram-serial`. Aliases (`regexp --set=1:bko_leaf`, each made
  `other>` plus its id): B2's five (`advanced>bko-rescue`,
  `advanced>bko-rescue-nomodeset`, `advanced>more>bko-rescue-serial`,
  `advanced>more>bko-rescue-toram`, `advanced>more>bko-rescue-toram-serial`)
  and LR3's five (`other>advanced>bko-rescue`, ... `-toram-serial`). Restore
  and backup paths (`other>bko-restore`, `other>bko-backup`, the top two, the
  serial twins) stay refused.
- **`bko-holt stick --boot-default`** (holt/src/stick/boot.rs): takes the five
  new paths, B2's five and LR3's five (`LR3_PATHS`), and writes the id as
  given. B2's boot on every menu that reads `boot.env`, an LR3 path on a menu
  from LR3 on, a new path only on this menu; with the stick's grub.cfg on
  /cdrom an id its menu doesn't know is refused (exit 1) with the ones to give
  instead. bs1-to-stick keeps `advanced>bko-rescue`.
- **`--test` default**: `other>bko-rescue-serial`, in the same 64-byte field.

**Harness.** boot-test.py: `TORAM_PATH` is `other>bko-rescue-toram-serial`,
`TEST_DEFAULT` `other>bko-rescue-serial`; `menu-lowmem` now wants `toram
bko.lowmem=auto` on the top two, `bko.lowmem=auto` on no other entry and
`bko.lowmem` on none; `menu-top` wants the top two's serial console on a
`--test` image only. New `--default-restore MIB` boots `bko-restore-ram` (made
the default in the overlay) in a guest of MIB MiB, reads the console's line and
the restore's "No backups found" screen on the serial line, and runs
`stick/linux/auto-lowmem-checks.sh` (under 3.0 GiB: no RAM copy, the mark, the
cap, zram all of RAM) or `auto-toram-checks.sh` with toram-checks.sh (3.0 GiB
or more: copied, no mark, no cap, zram half). MIB must be 512-2816 or 3584 and
more (a guest's `MemTotal` is a little under its MiB, so none near the edge).
Boot modes (stick/boot-modes.sh): `uefi-default-restore-2g` (2048 MiB) and
`uefi-default-restore-4g` (4096 MiB; it was `-3g`, 3072 MiB, before the edge
moved to 3.0 GiB, where a 3 GiB guest switches).
stick-backup-qemu.py's `bko_entry` paths are `other>bko-*-serial`.
testvm/restmem/inimage.sh takes boot-test's `TEST_DEFAULT` (or an older menu's
alias); its `--default` (AL5) boots the top "Restore this PC" itself, made the
overlay's default with its command line as built but for `bko.restore`, blanked
in place so that the console shows its menu for img-boot.py: the initrd then
decides as on a real PC of that size, and inimage-inner.sh runs load under
`lowmem_cap` whenever the image is in low-RAM mode (`bko.lowmem` or the mark).

**AL5 results (2026-12-15).** A `--test` image built on Chopin from main
0e8ceca3 (the edge at 3.0 GiB), `backotter-live-linux-dev.20261215.0e8ceca-amd64.img`
(sha256 9fc18de3...), with a bko-holt built by `build-holt.sh linux` from
d4a2e470 (holt/ is the same at 0e8ceca3; not promoted; rustic-bko
0.12.0+backotter.8 and bko-rescue 0.1.0 from Chopin's bko-bin and rescue-bin).
Not an image round: nothing promoted, published or pinned (the Bazzite run's
pin was a T2_HOST_ROOT of its own, deleted after).

- **Boot modes** (`stick/boot-modes.sh`, width 1, on Czerny, Cage, Copland and
  Chopin; the zoo attached to all but uefi-backup-ram and
  uefi-restore-ram-otherdisk): all 23 Linux modes PASS, 0 failed checks,
  ro-boot-zoo ok on all 21 with it: bios, uefi, uefi-secureboot, cdrom,
  cdrom-uefi, bios-2stick, uefi-2stick, uefi-secureboot-2stick,
  uefi-2stick-oldmenu, the three toram, the three toram-lowmem (casper's own
  fall-back through `other>bko-rescue-toram-serial`), the three toram-repo,
  uefi-backup-ram, uefi-restore-ram-otherdisk, uefi-boot-env (the aliases), and
  the two new ones. menu-top, menu-timeout, menu-restore, menu-lowmem and
  menu-paths (all 9 paths the harness boots) passed on every mode.
  - uefi-default-restore-2g (2048 MiB, `MemTotal` 2,001,964 kB): no RAM copy
    (/cdrom iso9660 on the stick), the mark 2001964, lowmem_mode "automatic:
    under 3.0 GiB of RAM", the cap line (2 threads), zram0 1,955 MiB (all of
    RAM, the drop-in `min(ram, 8192)`), the console's "This PC has 1.9 GiB of
    RAM: running from this stick in low-RAM mode; leave it plugged in until the
    restore ends.", the any-disk restore's "No backups found ..." over the zoo
    (no prompt), m at its question.
  - uefi-default-restore-4g (4096 MiB, `MemTotal` 3,996,964 kB): copied to RAM
    (854 MiB in a tmpfs of 897), no mark, lowmem_mode off, no cap, zram0 half
    (1,951 MiB), "Running from RAM: you may unplug the stick once it says so".
- **Bazzite from the top "Restore this PC"** (`testvm/restmem/inimage.sh
  --default`, 2048 MiB, 2 CPUs, Clementi; the A100's backup read from the REST
  server read-only): PASS (load exit 0, no OOM kill) in 254 s. The initrd
  logged "BackOtter: 1920248k of RAM, under 3.0 GiB: low-RAM mode, running
  from the stick (no copy to RAM)", the console "This PC has 1.8 GiB of RAM:
  running from this stick in low-RAM mode; leave it plugged in.", and load ran
  under lowmem_cap ("low-RAM mode (automatic: under 3.0 GiB of RAM): the
  archiver runs with 2 thread(s) ..."): tree anon peak 620 MiB, tree RSS peak
  640 MiB, lowest available 741 MiB, zram 189 MiB stored in 132, zram0 1,875
  MiB (all of `MemTotal`), the archiver at 2 threads by the cap (CPUs 0-1,
  at most 13 OS threads), /run peak 22 MiB (rescue-ram.md's measured table).
  LR6's `bko.lowmem` boot on the same host and backup: 277 s, 769 / 730 MiB,
  600 MiB lowest.
- Records: `~/backotter-work/al5-records/` on each of the five hosts (Clementi:
  `~/backotter-work/restmem/al5-bazzite/`); the image, the bko-holt build, the
  trees and the fetched repository deleted.

| Step | What | Where |
|------|------|-------|
| AL1 | The initrd's switch and mark; the menu (no low-RAM entries, Advanced flattened, `bko.lowmem=auto`) | `make-img.sh` |
| AL2 | `lowmem_mode`, the mark in `lowmem-zram` and checks.sh, the console's line, the hint removed | `stick/layer`, `stick/linux` |
| AL3 | Paths and aliases: `boot.env`, `--boot-default` (LR3's paths as aliases), `bko_entry` | `holt/src/stick`, `boot-test.py`, `stick-backup-qemu.py` |
| AL4 | `--default-restore` and the two boot modes; unit tests | `boot-test.py`, `boot-modes.sh`, `testvm/test2/tests` |
| AL5 | A `--test` image from this commit: uefi-default-restore-2g and -4g, and the Linux boot modes; Bazzite from the top entry at 2 GiB (`inimage.sh --default`) (done 2026-12-15 from 0e8ceca3: 23/23 modes PASS, Bazzite PASS, "AL5 results") | farm |

## Decisions (the user, 2026-12-11)

- **D1.** The top level is Restore, Back up and Advanced; the top two run from RAM,
  and Advanced runs from the stick (the user's proposal).
- **D2.** "Restore from local archive" means this stick or any disk, and the item is always shown.
- **D3.** No timeout: GRUB waits for a key.
- **D4.** The plain menu (console/TUI) and safe graphics go in Advanced.
- **D5.** The serial twins stay, in Advanced.
- **D6.** Headless: GRUB's menu also goes to serial, and a per-stick boot default lives on the config partition.
