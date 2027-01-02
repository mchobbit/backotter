# A pretty boot for the Linux rescue image: Plymouth splash and a themed GRUB menu

Status: spec, proposed 2026-12-20; revised the same day after a feasibility
review and a completeness review; approved by the user 2026-12-20 with every
open question's recommendation (OQ1-OQ20). After PL1a and PL1b the user
accepted, on 2026-12-20, the nine design changes PL1 forced and the size
choices as recommended: the base keeps its old `/boot/initrd.img`, the casper
initrd is built at `COMPRESSLEVEL=19`, and the run-from-RAM time is measured
again in PL10. After PL3 the user chose, on 2026-12-20, to read the size
budget against a same-day control slim built without plymouth (PL3:
squashfs +5.73 MiB, casper initrd +0.92 MiB, both within); the layer keeps
its old `/boot/initrd.img`, as the slim does; and arm64 gets an arm64 slim
with plymouth, built on Bigfoot (OQ13, option (a)). The user asked on 2026-12-20
for a boot that is not "ugly" and "text-y", and chose "option 2 + menu": a
BackOtter-themed Plymouth splash on Plymouth's built-in two-step plugin, plus a
themed GRUB menu. A quiet kernel line and a large console font come with it.
Work is on branch `plymouth` (worktree `~/git/backotter-plymouth`, cut from main
a2ac113f), at the user's request; the main machine merges it when the user says.
Built so far (2026-12-20, PL9 2026-12-21; not yet in any image): PL1a,
PL1b, PL2, PL3 (the amd64 slim `slim-20261220` and the arm64 slim
`slim-20261220-arm64`, both in `/bkoscratch/imgbuild/plymouth/`), PL4 (with the layer `layer-20261220`;
`layer-20261220-pl8` beside it has PL7's launcher too), PL5 (the theme in the
initrd, the RAM copy's bar, `SCREEN` on the screen entries), PL6 (the themed
GRUB menu), PL7 (the failed-units line, the doubled font) and PL8 (the
`--screen` harness and its five *round* modes; a scratch `--test` image
passed all 16 of `MODES_linux` before PL8's review fixes, 16/16 modes rc=0,
`/Users/mchobbit/backotter-work/plymouth-PL8`), each with its review's
fixes, and PL9 (these docs: boot-menu.md, ui.md, rescue-tui.md). PL1c
(arm64 QEMU, Bigfoot) has not run, so arm64 gets no `SCREEN` words. Next:
PL10. Linux image only (`backotter-live-linux-*.img`, from
`stick/make-img.sh`): amd64 first, arm64 as far as the facts below allow.
The other six platforms keep their own loaders and consoles.

**GRUB's look changed on 2026-12-27.** The user chose three of five designs.
All three are built: "Golden River", a sunset picture with an otter; "Hello", a
large otter beside a white card, which the menu shows; and "Origami", an otter
and hills of folded paper. GRUB's menu no longer looks like the splash. The splash itself is
unchanged. The sections "The look" and "GRUB theme" describe what is built
now; the results of PL1 and PL10 are from the older, plain blue-grey menu.

The plan builds on the branch `bko-rescue` (RT13, built 2026-12-19:
the launcher on tty1, its font pick, the dry-run entry, boot-test.py's new
`MENU`). The steps that touch the console, the entry list or boot-test.py
(PL5, PL7, PL8) waited until `bko-rescue` was in main and main was merged
into `plymouth`. `bko-rescue` is in main now (6c7aedc1, with
`bko-rescue-gui`), and main is merged into `plymouth`; PL5, PL7 and PL8 are
built on it.

## Today

- **GRUB.** A text menu, white on black, `loadfont unicode`
  (make-img.sh:441-453). Every entry sets `gfxpayload=keep` and boots
  `linux /casper/vmlinuz ... layerfs-path=... hostname=backotter nopersistent
  $bko_media EXTRA ---` (`entry()`, make-img.sh:430-438). No `quiet`, no
  `splash`. On amd64 the menu goes to the serial port too
  (`terminal_output console serial`, `SERIAL_CFG`, make-img.sh:378-385). No
  `gfxmode` is set, so a BIOS boot stays in VGA text mode and the kernel gets
  no framebuffer.
- **Kernel and initrd.** All kernel and casper text scrolls on tty1. The
  run-from-RAM copy is one `cp -a` with no progress (make-img.sh:745). Its
  patch prints an unconditional `mount -t tmpfs ...` line (make-img.sh:693).
- **No Plymouth anywhere.** Checked on Chopin (slim-20261120, from
  `ubuntu-26.10-live-server-amd64.iso`): no plymouth package in the slim base,
  and `lsinitramfs slim/initrd | grep -ic plymouth` is 0. The stock ISO's
  `ubuntu-server` layer has plymouth, but make-img.sh drops that layer
  (make-img.sh:884-886).
- **The base's initramfs tool.** The base has dracut 112-7 and a 34 MB
  `/boot/initrd.img` inside the squashfs. It carries initramfs-tools-core
  and initramfs-tools-bin (0.151ubuntu3, in the slim manifest), but not the
  initramfs-tools package itself, and not casper: slim installs those two only
  in its throwaway overlay (slim-base-layer.sh:485-530), on purpose. So no casper unit (no
  casper-stop) runs in the image.
- **tty1 on main.** agetty `--noreset --noclear --autologin root` runs
  `/usr/lib/backotter/console` (stick/layer/etc/systemd/system/
  getty@tty1.service.d/60-backotter-console.conf), the bash placeholder: it
  clears the screen and shows the status and `Choose [1-6]:`
  (console:249-325). The console font is console-setup's `Fixed 8x16`.
- **tty1 on `bko-rescue`.** RT13's launcher (rescue-tui.md, "What RT13
  built") runs bko-rescue on tty1. It picks the tallest Uni2-Terminus font
  that leaves 80x24 (`pick_font`, `set_font`, console:368-406 on that branch),
  runs `dmesg -n 1` (:454), and shows a first-notes screen (`first_notes`,
  `NOTE_S`, :434-447) when there is a RAM line or a remote-access note. The
  same branch adds the GRUB entry "BackOtter rescue (dry run)"
  (`bko-rescue-dry-run`, `bko.dry-run`) and a `MENU` in boot-test.py that also
  matches bko-rescue's first screen.

## Goals

1. From GRUB to the console, a screen boot shows BackOtter's look: a themed
   GRUB menu, then a splash with the logo and a spinner, then the console.
   (Since 2026-12-27 the menu and the splash have different looks.)
2. Nothing is hidden. Esc shows the boot messages. Any failure (an initrd
   panic, an emergency shell, a failed unit) ends on a text screen that says
   so. The menu says which keys do what. A plain text boot stays one menu
   item away.
3. Run from RAM shows how far the copy has got.
4. The console comes up in a large, readable font.
5. Serial-console entries, and every entry whose console is the serial line,
   stay plain text: no splash, no `quiet`, and the harness's existing serial
   regexes match unchanged.
6. It works on the firmware framebuffer alone (simpledrm). No GPU driver is
   needed for any of it.

## Non-goals

- No GPU driver added to or removed from the image. The initrd does gain
  initramfs-tools' `minimal_drm` modules (bochs, cirrus, virtio-gpu,
  vboxvideo), which plymouth's `FRAMEBUFFER=y` brings in, so those load
  earlier than today (OQ19). No real-PC GPU driver (i915, amdgpu, nouveau)
  enters the initrd. All drivers still load on the normal entries
  (rescue-ram.md, "Decided: keep all firmware and drivers").
- No script-plugin theme, no animation beyond the stock spinner frames, no
  sound.
- No splash for the other platforms, and none for restored systems (bko-holt
  keeps their own `boot_prompt` handling, rescue-screens.md:2649).
- The GUI under cage is not built here (ui.md:134-147; branch
  `bko-rescue-gui`). This spec only fixes the hand-off rules it must follow.

## Facts this design rests on

Checked on Chopin, read-only, 2026-12-20, unless marked *Check* (still
open) or PL1a/PL1b (QEMU scratch runs on Cinqcent, 2026-12-20; see "PL1
results" at the end of this section).

**Kernel** (7.3.0-11-generic, the slim's): `CONFIG_DRM_SIMPLEDRM=y`,
`CONFIG_SYSFB_SIMPLEFB=y`, `CONFIG_FB_EFI` and `CONFIG_FB_VESA` not set,
`CONFIG_FRAMEBUFFER_CONSOLE_DEFERRED_TAKEOVER=y`, `CONFIG_FONT_TER16x32=y`,
`CONFIG_DRM_PANIC=y`, `CONFIG_LOGO` not set; `DRM_BOCHS` and `DRM_VIRTIO_GPU`
are modules. So the firmware framebuffer is a DRM device (simpledrm via sysfb)
from the first moment, with no initrd module. Plymouth's `drm.so` renderer can
use it.

**Slim base.** No plymouth, no plugins, no themes. Installed: `kbd`,
`console-setup`, `libdrm2`, `libpng16-16t64`, GRUB 2.14 BIOS bits,
`grub-gfxpayload-lists`, dracut 112-7. Not installed: cairo, pango,
fontconfig, any font in `/usr/share/fonts` (the directory is missing).
`/usr/share/consolefonts` has the Uni2 and Uni3 Terminus fonts, every one a
512-glyph PSF2 (today's Uni2-Fixed16 is 512-glyph too, so a Terminus font
loses no colours), and `setfont`. `/usr/share/pixmaps/ubuntu-logo-text-dark.png`
is there. The initrd has `setfont`, `loadkeys`, `Uni2-Fixed16.psf.gz` and a
`du` (the RAM-copy patch already runs `du -ks`, make-img.sh:736).

**Signed GRUB** (`grubx64.efi` on the 26.10 ISO, `2.14-2ubuntu1`, 95 built-in
modules, parsed from its mods section): `gfxterm`, `gfxmenu`,
`gfxterm_background`, `png`, `jpeg`, `font`, `efi_gop`, `video`, `serial`,
`trig` are built in. `all_video`, `efi_uga`, `tga`, `vbe` are not. Under
Secure Boot GRUB loads no module from disk (make-img.sh:222-225), so the theme
may use only built-in modules. BIOS GRUB loads modules from the ISO's
`boot/grub/i386-pc` (make-img.sh:338-339), which has `all_video`, `vbe`,
`gfxmenu`, `png` and the rest.

**GRUB fonts under Secure Boot** (grub2-unsigned 2.14 source): lockdown marks
font files for verification and shim rejects them (kern/lockdown.c,
kern/efi/sb.c); files on `(memdisk)` are exempt (kern/verifiers.c); a bare
`loadfont unicode` finds `(memdisk)/fonts/unicode.pf2` first (font/font.c).
Theme, PNG and config files are not verified. So under Secure Boot the only
font is the memdisk's, and a theme naming any other font falls back to text
there (Debian #1034535 is the same trap). PL1a, 2026-12-20: the signed
`grubx64.efi`'s memdisk is a squashfs holding `fonts/unicode.pf2` (the same
bytes as the ISO's) and a `grub.cfg` that sources `$prefix/x86_64-efi/grub.cfg`
first. The font's name is "GNU Unifont Regular 16" (`lsfonts`). Under OVMF
with SB the memdisk font loads, `loadfont` of the ISO's copy gives `error:
prohibited by secure boot policy.`, and gfxterm draws the themed menu. A
theme naming "Unifont Regular 16" draws the same pixels, only because
`grub_font_get` falls back to the first loaded font (font.c:912-930). Today's
EFI menu is on the console terminal, so a failing `loadfont` would not show.
The A100 has SB off (a100-secure-boot-off), so only QEMU tests this path.

**GRUB outputs** (normal/menu.c, term/gfxterm.c): with `theme` set, gfxmenu
draws on gfxterm and every other active output, the serial port included,
still gets the text menu. But gfxterm and `console` both draw on the screen,
so gfxterm takes `console`'s place: after that only GRUB's own `serial
--unit=0` (0x3f8) carries the text menu. A firmware's own console redirection
(OVMF's TerminalDxe, a BMC, COM2, a PCI 16550; boot-menu.md "Headless boxes"
item 1 and "Serial noise under UEFI in QEMU")
reads `ConOut`, which GRUB no longer writes, so on any port but COM1 such a
box sees no menu (OQ16). PL1a, 2026-12-20: boot-test.py's `grub-serial`
check (boot-test.py:850-856) passes in every themed run, and `COUNTDOWN`
(boot-test.py:346) sees 10 down to 0. COM1 loses OVMF's TerminalDxe copy and
keeps GRUB's own. This OVMF build mirrors `ConOut` to COM2 by default: plain
runs show the menu there, themed runs show nothing, and `set bko_menu=text`
brings it back (OQ16's loss, seen).

**GRUB modes.** PL1a, 2026-12-20, both confirmed with the source cited:
`gfxmode=auto` on efi_gop keeps the GOP's current mode (efi_gop.c:379-391),
which is not always the panel's native one; simpledrm then gets the same mode
as today. OVMF's own mode is 1280x800, with or without EDID. vbe's `auto`
takes the EDID preferred mode, else the panel info, else 640x480
(vbe.c:568-604, :994-1006); QEMU gives 1280x800 with EDID and 640x480 with
`edid=off`. On EFI, `gfxpayload=WxH` alone does not change the mode the
kernel gets (PL1b), but `gfxmode=640x480` with `gfxpayload=keep` does (PL1a).

**Plymouth** (26.10: `24.004.60+git20250831.4a3c171d-0ubuntu10.1`; upstream
4a3c171d, Ubuntu packaging read for the rest; the feasibility review read the
Debian 24.004.60 sources, older than that snapshot):

- Ubuntu starts plymouth only with `splash` on the kernel line (the
  initramfs-tools `init-premount/plymouth` script and the
  `ConditionKernelCommandLine=splash` that ubuntu-add-splash-option.patch
  adds to `plymouth-start.service`). An entry without `splash` gets no
  plymouth at all.
- If `/sys/class/tty/console/active` names any console besides the VT,
  plymouth draws no graphics anywhere and forces the details view
  (ply-device-manager.c, in 24.004.60 as well). So `console=ttyS0` entries
  stay text twice over.
- Ubuntu sets `UseSimpledrm=1`, `ShowDelay=0`, `DeviceTimeout=8`
  (enable-usesimpledrm.patch, plymouthd.defaults). The drm renderer skips a
  simpledrm output at 640x480, 800x600 or 1024x768, waiting for a native
  driver, until `DeviceTimeout` (8 s) or a forced open (drm/plugin.c
  `check_simpledrm_resolution`, :1530-1555). PL1b, 2026-12-20, on the
  0ubuntu10.1 build: the snapshot has that function, and main.c:454-461 parses
  `plymouth.use-simpledrm=N` as a number (`>=2` forces the open,
  main.c:2697-2701). The bare word gives 1, which `UseSimpledrm=1` already
  sets, so it does nothing. At 800x600 and 1024x768, with simpledrm alone, no
  word and the bare word both leave the screen black until 22.1 s; `=2` shows
  the splash at 10.1 s (OQ11).
- When a native DRM driver binds later (i915, amdgpu; bochs or virtio-gpu in
  QEMU), plymouth moves to it: a visible blink, perhaps a new resolution.
- The two-step plugin is in package `plymouth-theme-spinner`, not `plymouth`
  (Ubuntu's debian/*.install). Its hard Depends are `plymouth (=)`,
  `plymouth-label (=)` and `lsb-release` (packages.ubuntu.com, 26.10,
  0ubuntu10.1). `plymouth-label` is the pango label plugin: it Depends on
  `fonts-ubuntu`, `fontconfig-config`, `libcairo2`, `libpango-1.0-0`,
  `libpangocairo-1.0-0` and `libglib2.0-0t64`, and cairo brings libx11,
  libxcb and libxrender. `--no-install-recommends` skips none of these. So
  the label plugin is pango's, with Ubuntu's fonts, whether we want it or not
  (OQ4). PL1b, 2026-12-20 (`apt-get -s`): 31 new packages, 19,752 KiB
  installed; the base already has `lsb-release` and `libglib2.0-0t64`.
- The hook (`plymouth.hook`, `set -e`) copies the theme named by the
  `default.plymouth` alternative and that theme's plugin, `details.so`,
  `drm.so`, `frame-buffer.so`, `label-pango.so` for a graphical theme, the
  details and text theme directories, the fonts and fontconfig files pango
  needs, `/etc/os-release`, and for a graphical theme
  `/usr/share/pixmaps/ubuntu-logo-text-dark.png` (in the base, see above).
  PL1b, 2026-12-20: `default.plymouth` has one alternative only, bgrt
  (priority 110, from the plymouth-theme-spinner postinst); spinner is not
  registered, and `text.plymouth` has no alternatives at all. The hook copies
  `text.so` only when a text theme is the default, so the initrd has no
  `text.so`. Out of the box the initrd gets bgrt, spinner, two-step and
  label-pango, which is all two-step needs. pango finds only the fonts the
  hook copies: `Ubuntu[wdth,wght].ttf`, `UbuntuMono[wght].ttf` and
  `UbuntuMono-Italic[wght].ttf`, families "Ubuntu" (a variable font, so
  "Ubuntu Light" works) and "Ubuntu Mono".
- two-step (24.004.60 source): `show_splash_screen` fails without
  `lock.png`, and `ply_entry_load` needs `entry.png` and `bullet.png`; a view
  that fails to load fails the splash, with no error. PL1b, 2026-12-20:
  plymouth then falls back down main.c:499-540's chain to the
  `default.plymouth` theme, bgrt (the firmware's logo and the Ubuntu logo on
  black), and to details only if that fails too. `plymouth.splash=text` shows
  bgrt as well (no `text.so`). The mode keys are `Title` and `SubTitle`. The
  background is a gradient from `BackgroundStartColor` to
  `BackgroundEndColor`. Labels have no colour key: they are white
  (ply-label.c:73; two-step never calls `ply_label_set_hex_color`, PL1b).
  `UseEndAnimation` defaults to true, which adds time at quit. The SB-off
  emblem shows only when its file is in the theme. Esc uses the in-splash
  console viewer only when `ply_console_viewer_preferred()`, else the details
  view; PL1b saw the viewer, and a second Esc returns to the splash.
- The hook's conf-hook sets `FRAMEBUFFER=y`, so initramfs-tools adds the
  `minimal_drm` modules (bochs, cirrus, virtio-gpu, vboxvideo). PL1b: it
  also adds vga16fb, appletbdrm, gm12u320, the tiny SPI panels,
  thinkpad_acpi and nvram; still no i915, amdgpu or nouveau.
- `plymouth.splash=NAME` on the kernel line picks a theme, but only one that
  is in the initrd. PL1b, 2026-12-20: honoured before any other choice
  (`find_override_splash`, main.c:2667-2669; trace main.c:435).
- Boot-up progress is an estimate from `/var/lib/plymouth/boot-duration`, 60 s
  when that file is missing. A live medium never keeps it, so a boot-up
  progress bar would be fiction.
- `plymouth system-update --progress=N` drives the bar only in the updates,
  system-upgrade, firmware-upgrade and system-reset modes. `plymouth
  change-mode --system-upgrade` and `--boot-up` switch modes.
- systemd side: `getty@.service` is `After=plymouth-quit-wait.service`, so
  tty1's autologin starts only after plymouth has quit; `emergency.service`
  and `rescue.service` run `plymouth --wait quit` first (both checked in the
  base's units); initramfs-tools' `scripts/panic` runs `plymouth quit`.
  `plymouth-quit-wait.service` has `TimeoutSec=0`. PL1b, 2026-12-20:
  `serial-getty@.service:15` is `After=plymouth-quit-wait.service` too, and a
  stopped plymouthd kept the serial getty down.
- `plymouth-read-write.service` (oneshot, `DefaultDependencies=no`,
  `Before=sysinit.target`, no timeout) runs `plymouth update-root-fs
  --read-write`. PL1b: with plymouthd stopped it never ends, so
  `sysinit.target` never comes, and `plymouth --ping` blocks instead of
  failing.
- PL1b: a mode change (`change-mode`) reloads the theme's PNGs from the
  current root, so the theme must be in the root fs as well as the initrd.
- Shutdown and reboot run a new plymouthd from the root fs (plymouth-poweroff,
  -reboot, -halt, -kexec), also gated on `splash`.
- arm64: ACPI SPCR adds a serial preferred console even with no `console=`,
  and plymouth then forces text (consistent with 24.004.60's device manager).

**initramfs-tools `quiet`.** `quiet` hides casper's `log_*_msg` lines; they do
not reach plymouth (research of scripts/functions `_log_msg`). PL1b,
2026-12-20: `log_warning_msg` is silenced too (the low-RAM boot with and
without `quiet`), so BackOtter's two low-RAM lines (make-img.sh:722, :729)
vanish under `quiet`.

### PL1 results

PL1a and PL1b ran on Cinqcent on 2026-12-20, in QEMU 11.1.2 (OVMF with and
without SB, SeaBIOS), under `cmp-run.sh --reserve`. PL1a used a copy of the
20261217 `--test` image with a hand-edited grub.cfg and test themes. PL1b
used a copy of the slim rootfs with plymouth installed, the squashfs and
casper initrds rebuilt, and a scratch make-img.sh. Screendumps, logs and both
reports: `/Users/mchobbit/backotter-work/plymouth-pl1` (PL1a) and
`/Users/mchobbit/backotter-work/plymouth-pl1b/PL1b` (PL1b).

**Sizes against the budget** (PL1b, measured):

| What | Today | With plymouth | Change | Budget |
|---|---|---|---|---|
| squashfs, rebuilt `/boot/initrd.img` kept | 817,156,096 B | 828,846,080 B | +11.15 MiB | 10 MiB: over |
| squashfs, old `/boot/initrd.img` kept | | | +4.06 MiB (the packages) | within |
| squashfs, `/boot/initrd.img` left out | | 787,415,040 B | -28.4 MiB | within |
| casper initrd, zstd -1 (default) | 83,306,742 B | 91,023,669 B | +7.36 MiB | 6 MiB: over |
| casper initrd, `COMPRESSLEVEL=19` | | | about +0.46 MiB net against today's | within |

The rebuilt base initrd grows from 34.0 to 41.6 MB. `COMPRESSLEVEL=19`
costs about 15 s of build time. The user chose (2026-12-20): the old
`/boot/initrd.img` kept (+4.06 MiB) and `COMPRESSLEVEL=19` (about +0.46 MiB).

**Boot time, QEMU start to the console menu** (PL1b; means of 3 runs where
three are given; noise about ±0.7 s; budget 1 s):

| Mode | Today | Splash | Change |
|---|---|---|---|
| UEFI | 26.95 s | 27.66 s | +0.71 s (getty@tty1 +0.59 s): within, near the noise |
| BIOS, `gfxpayload=keep` | 25.97 s | 26.24 s | +0.27 s (+0.40 s): within |
| BIOS, vbe 1024x768 | 25.59 s | 26.20 s | +0.61 s (+0.68 s): within |
| UEFI run from RAM | 27.48 s | 29.32 s | +1.84 s (+2.16 s): over |
| UEFI, stick at 40 MB/s | 28.54 s | 29.86 s | +1.32 s (+0.82 s), one run |
| UEFI run from RAM, stick at 40 MB/s | 51.35 s | 52.76 s | +1.41 s (+1.43 s), one run |
| UEFI with SB | none | 27.08 s | no baseline |

- The run-from-RAM excess is in the initrd. The prototype added a 1 s sleep
  after 100% and two mode changes that reload the PNGs; a run without the
  sleep was not measured (still open).
- The splash is on screen from 9.1 s to about 22-23 s on UEFI, 8.1 s to
  about 21 s on BIOS. At 800x600 and 1024x768 without `=2` it first shows at
  22.1 s.
- The GRUB theme adds about 0.8 s before the menu under UEFI+SB (plain
  2.7-3.0 s, themed 3.5-3.7 s) and 0.1 s on BIOS (PL1a), with a 2.6 KB
  placeholder theme; a real logo may cost more.
- Still open: no run combined PL1a's GRUB block with PL1b's splash. PL1b's
  BIOS rows had no GRUB theme, and their splash came from bochs-drm, not the
  spec's vbe and simpledrm path. PL10 measures the real image.

## The look

This was one look from GRUB to the console. Since 2026-12-27 GRUB has its own
("GRUB theme"), and the list below holds for the splash. No asset exists in the repo today (no svg,
png, pf2, psf, ttf or otf in `git ls-files`), and no BackOtter logo or
palette is defined anywhere. The only palette is the planned GUI's
(`rescue-gui/bko_rescue_gui/qml/Theme.qml` on branch `bko-rescue-gui`).
Proposed (OQ1, OQ2):

- **Background:** a flat colour, #1F2937 (the GUI's top bar), no full-screen
  picture in the splash. A flat colour fits any resolution and aspect. Two-step draws a
  gradient, so `BackgroundStartColor` and `BackgroundEndColor` are both
  #1F2937.
- **Logo:** one PNG, the "watermark", centred a little above the middle
  (vertical .40).
- **Spinner:** the stock spinner theme's throbber frames, below the logo
  (vertical .70). The boot-up mode has no progress bar (see above).
- **Progress bar:** only for the run-from-RAM copy, accent #2563EB on
  #374151, with the percentage ("Run from RAM").
- **Text:** one line under the spinner for messages (`plymouth
  display-message`), and a subtitle line, "Esc: boot messages", so the key is
  not hidden. Text in white (two-step has no colour key, PL1b), in "Ubuntu"
  (the font the hook copies; "Ubuntu Light" for the title); the Esc log in
  "Ubuntu Mono".
- **No Secure Boot warning badge:** the theme ships no `emblem-warning.png`
  (two-step draws it only when SB is off and the file is there).
- **No end animation:** `UseEndAnimation=false`, for the boot-time budget.
- **GRUB** has designs of its own ("GRUB theme" has the rest):
  - **Hello**, the one the menu shows: a cream wall, a small "BackOtter", a very
    large "Hello.", the line "Let's look after this PC.", and a white card with
    three rows. Each row has a coloured icon, a title, a short explanation and
    an arrow. The selected row is honey yellow. A very large otter looks over
    a ledge beside the card, its paws on the edge.
  - **Golden River**: a picture of an otter that floats on its back in a river
    at sunset, the name BackOtter, the line "Take your time. We'll do this
    together.", three tall rows with an icon and smooth lettering, and a white
    pill behind the selected one.
  - **Origami**: a dark grey ground with an otter that walks between purple,
    pink and yellow hills, all of folded paper. Above the otter are the name
    BackOtter, the line "One step at a time." and three rows, each with a
    coloured round, a title and a short explanation. The selected row is a
    lighter sheet with a yellow edge and a folded corner.

HiDPI: plymouth has no @2x lookup. It draws 1x images upscaled by its device
scale (2 at 2880x1620 and above, force-scale-guessing.patch). Ship 1x assets
only; they go a little soft on 4K screens. GRUB does not scale fonts at all:
Unifont 16 is small on a 4K panel (OQ7). GRUB's first screen has no such text:
its words are pictures, in four sizes (Golden River) or five (Hello, Origami).
In Hello and Origami the same is true of "Other Options...".

## Where everything goes

The engine goes in the slim base. The look goes in the BackOtter layer, and
make-img.sh takes it from there. So new artwork needs no new slim.

| What | Where | How it gets there |
|---|---|---|
| plymouth, libplymouth5, plymouth-theme-spinner (two-step), and what its Depends force: plymouth-label (pango), fonts-ubuntu, fontconfig-config, cairo, pango and the X11 client libraries (lsb-release and glib are in the base already) | slim base squashfs | `apt-get install --no-install-recommends` in slim-base-layer.sh after the full-upgrade (:260-302); PL1b's `apt-get -s`: 31 new packages, 19,752 KiB installed |
| no alternatives step | slim base | `default.plymouth` stays bgrt (its only alternative, PL1b); Ubuntu's hook then copies spinner, two-step, label-pango and Ubuntu's fonts into the initrd as is; `plymouth.splash=bko` picks our theme; no BackOtter initramfs hook |
| the theme `bko`: bko.plymouth, watermark.png, and every PNG of the base's spinner theme but `emblem-warning.png` (throbber and animation frames, lock, entry, bullet, box, progress pieces) | squashfs, for the shutdown splash and for mode changes, which reload the PNGs from the current root (PL1b) | `stick/layer/usr/share/plymouth/themes/bko/` (a new directory: a drop-in, allowed by build-backotter-layer.sh:63-65); bko.plymouth and watermark.png from the repo, the spinner PNGs copied at layer build from the base (the layer is built on an overlay of `SLIM/rootfs`, build-backotter-layer.sh:58) |
| the same theme | casper initrd | make-img.sh's appended cpio (:554-840), taken from the layer squashfs with `unsquashfs` (one copy feeds both); later cpio entries win, as the casper script patches already rely on |
| the splash watchdog: `scripts/init-premount/backotter-splash-watchdog` and its line in `scripts/init-premount/ORDER` (PL10 F1; it replaced PL4's `backotter-splash-guard.timer`, `.service` and `/usr/lib/backotter/splash-guard`) | casper initrd | make-img.sh's appended cpio, from `stick/initrd/` (with `SCREEN` only) |
| the stuck-splash drop-ins: `plymouth-quit.service.d/`, `plymouth-read-write.service.d/` and `plymouth-start.service.d/60-backotter-stuck-splash.conf` (PL10) | squashfs | `stick/layer/` (new files) |
| the thermald drop-in: `thermald.service.d/60-backotter-unsupported-pc.conf` ("Failure visibility") | squashfs | `stick/layer/` (new file) |
| the theme choice | kernel line | `plymouth.splash=bko`: no base config file is edited, which the layer rule forbids |
| GRUB's designs (each its theme.txt, options.txt and pictures) | the ISO tree, `/boot/grub/themes/NAME/` | every directory of `stick/grub/themes/` in the repo, added to make-img.sh's `files` map, so md5sum.txt and `-map` follow |
| artwork sources | `stick/art/` | not installed; the pictures are committed; an img-inputs.tsv row (`none`) |

Why the engine is in the base, not the layer: the initrd is built only in
slim's throwaway overlay, whose lower dir is the base (slim-base-layer.sh:485-530);
nothing from the layer reaches it. And the plymouth client in the root must be
the same version as the daemon the initrd started. One install in the base
gives both. The spinner PNGs are copied into `bko`, not symlinked, because the
hook and the cpio take only the chosen theme's directory.

**Make-img.sh's checks.** With `SCREEN` on, make-img.sh `die`s unless
`lsinitramfs "$SLIM/initrd"` lists `two-step.so`, `label-pango.so` and
`plymouthd`, and unless the theme it appends has `bko.plymouth`, `lock.png`,
`entry.png`, `bullet.png` and `throbber-0001.png`. So a slim without the
packages, or a theme two-step would silently refuse, fails the build instead
of shipping a boot that silently shows bgrt (PL1b: the firmware's logo and
Ubuntu's). make-img.sh also `die`s unless every GRUB design is complete,
since a missing or bad picture costs a "Press any key" wait at every menu
level (PL1a; "GRUB theme"). `stick/grub/check-theme.py` does that check, for
every directory in `stick/grub/themes/`:

- theme.txt, options.txt and terminal.jpg are there, and the three entries'
  icons, unless the design has the file drawn-rows.txt: then theme.txt has the
  rows' words in other pictures and says which (`# row: TITLE`);
- so is every picture the theme files name, quoted or bare (comments don't
  count), and at least one piece of each `NAME_*.png` box;
- each PNG has 8-bit RGB or RGBA, or a palette with 8 bits a point and no
  transparent colour, and is not interlaced; and each JPEG is baseline, 8-bit,
  in three colours: what GRUB's png.c and jpeg.c read (png.c misreads a palette
  with 4 bits a point, and draws transparent colours solid);
- no font is named but "GNU Unifont Regular 16".

After make-img.sh has written the menu, `check-theme.py --rows` compares each
`# row:` list with the menu's titles ("GRUB theme", "Rows that are pictures").

**Size budget.** At most 10 MiB more in the squashfs and 6 MiB more in the
casper initrd (today 779.3 MB and 83 MB). The run-from-RAM copy (849 MiB,
rescue-ram.md) grows by the same squashfs delta, which matters at the low-RAM
edge (3.0 GiB `MemTotal`). pango's closure (cairo, pango, glib, harfbuzz,
freetype, fontconfig, pixman, the X11 client libraries, fonts-ubuntu) comes on
top of plymouth's own, in the squashfs and again in the initrd, so the budget
is tight. PL3 measures them again. Over budget, stop and ask.

PL1b measured both, and both are over as packaged (numbers in "PL1
results"): the squashfs +11.15 MiB, of which the packages are 4.06 MiB and
the rebuilt `/boot/initrd.img` the rest; the casper initrd +7.36 MiB at
mkinitramfs's default zstd -1. At `COMPRESSLEVEL=19` the initrd is about
0.46 MiB over today's. The user chose (2026-12-20) to keep the old
`/boot/initrd.img` and to build the casper initrd at `COMPRESSLEVEL=19`;
the run-from-RAM time (+1.84 s, with the prototype's 1 s sleep) is
measured again in PL10.

PL3 built the real slim on Chopin (`/bkoscratch/imgbuild/plymouth/slim-20261220`)
next to a same-day control slim built without plymouth (`control-20261220`),
so that the 73 package updates since slim-20261120 don't count against the
budget. The user chose (2026-12-20) to read the budget against that control:
the squashfs is +5.73 MiB (792.9 MB against 787.2 MB) and the casper
initrd, at `COMPRESSLEVEL=19`, +0.92 MiB, both within. The old
`/boot/initrd.img` is kept, in the slim and so in the image.

The arm64 slim (OQ13) was measured the same way on Bigfoot, 2026-12-20,
from Bigfoot's `ubuntu-26.04.1-live-server-arm64.iso` (it has no 26.10
arm64 ISO), as root in `bko.slice`:
`/bkoscratch/imgbuild/plymouth/slim-20261220-arm64` against a same-day
`control-20261220-arm64` built with the pre-plymouth script. The squashfs is
+6.04 MiB (955,518,976 B against 949,182,464 B; 480 packages against 444:
plymouth's 30 and six X11 client libraries that tier 1 orphans without it)
and the casper initrd, at `COMPRESSLEVEL=19` against the control's
mkinitramfs default, +1.00 MiB (83,133,372 B against 82,089,392 B), both
within. plymouth there is 0ubuntu8, not 26.10's
0ubuntu10.1. Tier 1's purge fires dracut's trigger on arm64's base (not on
amd64's), so slim-base-layer.sh puts the pre-plymouth `/boot/initrd.img`
back a second time after tier 1.

**The base's `/boot/initrd.img`.** PL1b, 2026-12-20: installing plymouth
fires the trigger, and dracut rebuilds the base's `/boot/initrd.img` (34.0 to
41.6 MB, mode 0600). The live image boots casper's initrd, not this one, and
nothing in the image reads it (only holt/src reads a target's `/boot`). PL3
keeps the old one (the user, 2026-12-20): it restores the pre-install
file after the packages go in, so the trigger's rebuild never reaches the
squashfs. PL3 also
asserts that the base manifest gains no initramfs-tools (slim-base-layer.sh
keeps it out on purpose) and that the overlay's `install initramfs-tools`
(slim-base-layer.sh:498) still works with plymouth installed.

The layer does the same (the user, 2026-12-20). Its packages' triggers
rebuild the base's `/boot/initrd.img-KVER` in the merged root, and the
rebuild lands in the layer's upper: 39,151,077 B in the image of
2026-12-17, about 45 MiB (46,104 KiB allocated) on the plymouth slim.
build-backotter-layer.sh's `keep_base_initrd` drops it from the upper once
the overlay is unmounted, and `/boot` with it when nothing else of the
layer's is there, so the base's file shows through (a `/boot` that stays
must not be opaque, or the build stops); putting the old file back through
the overlay would leave a full copy in the upper. A refresh keeps its parent's layer as it is (C2). Built 2026-12-20 on
Chopin on slim-20261220 (`/bkoscratch/imgbuild/plymouth/layer-20261220`):
40,071,168 B, against 78,905,344 B for the 2026-12-17 image's layer as
published and 39,960,576 B for that layer repacked without its initrd (the
theme's 105 files are 121 KB). No `/boot` in the layer; the merged root's
`/boot/initrd.img-7.3.0-15-generic` is the slim's (same sha256).

**Boot-time budget.** At most 1 s more from the menu's Enter to the console,
per mode, against today's image as the baseline (PL1b's numbers are in "PL1
results": UEFI and BIOS within, run from RAM over). The
method: on UEFI, `systemd-analyze` (firmware, loader, kernel, initrd,
userspace) plus `getty@tty1`'s start in the journal's monotonic time; the
splash modes have no serial kernel line to time from. QEMU leaves out GRUB
reading the larger initrd, which is slow from a USB stick on BIOS, and the
theme's draw; PL11's A100 run times those by hand. The 8 s `DeviceTimeout`
gap at 800x600 or 1024x768 is real (12 s of black in PL1b) and
`plymouth.use-simpledrm=2` removes it (OQ11).

## Kernel line per entry

The words for a screen boot, called `SCREEN` below:

```
quiet splash loglevel=3 systemd.show_status=true plymouth.splash=bko plymouth.use-simpledrm=2
```

`plymouth.use-simpledrm=2` forces the simpledrm open; the bare word does
nothing on Ubuntu (PL1b, OQ11). `systemd.show_status=true` is OQ18.

| Entry | id | Words added | Why |
|---|---|---|---|
| Restore this PC (release image) | `bko-restore-ram` | `SCREEN` | its console is the screen |
| Back up this PC (release image) | `bko-backup-ram` | `SCREEN` | same |
| Restore / Back up this PC on a `--test` image | same ids | none | their console is the serial line (make-img.sh:476-480) |
| Restore / Back up this PC (serial console) | `bko-restore-serial`, `bko-backup-serial` | none | serial |
| BackOtter menu | `bko-rescue` | `SCREEN` | screen, on every image (OQ6) |
| BackOtter menu (safe graphics) | `bko-rescue-nomodeset` | none | the plain text boot (OQ5) |
| BackOtter menu (serial console) | `bko-rescue-serial` | none | serial |
| BackOtter menu (run from RAM) | `bko-rescue-toram` | `SCREEN` | screen, on every image (OQ6) |
| BackOtter menu (run from RAM, serial console) | `bko-rescue-toram-serial` | none | serial |
| BackOtter rescue (dry run) (`bko-rescue` branch) | `bko-rescue-dry-run` | `SCREEN` | screen, on every image |

- No `fbcon=font:TER16x32`: on a 1024x768 screen it leaves 64x24, under the
  80x24 every bko-rescue screen needs (rescue-tui.md, "What's settled
  already", and the Fonts rule in "What RT13 built"). The font is picked
  at run time instead ("Console font").
- No `vt.global_cursor_default=0`: it would hide the cursor in tty2-6's root
  shells and at the console's prompt. Plymouth hides it while it draws.
- No `noprompt`: there is no casper-stop prompt in the image (see "Today").
- The rule is simple and testable: an entry gets `SCREEN` exactly when it has
  no `console=` word and no `nomodeset`. The words go with the entry's own
  extras, before `---` (`entry()`, make-img.sh:430-438).
- Every entry also gets `$bko_test_args` after `$bko_media`: empty in every
  image, set only by the QEMU tests, as `$bko_entry` is ("Tests"). It is
  exported, since the submenu's entries use it.
- `gfxpayload`: `entry()` gains an argument for it. `SCREEN` entries keep
  `gfxpayload=keep`. Every other entry sets `gfxpayload=text` on BIOS (`pc`)
  and `keep` on EFI, so the serial entries, the `--test` top two and safe
  graphics boot BIOS in VGA text exactly as today (the risk Ubuntu's
  `grub-gfxpayload-lists` exists for stays off them). As built (PL6, PL5):
  `entry TITLE ID EXTRA screen|text`; the build stops on a `screen` entry
  with `console=` or `nomodeset`, a `text` entry with neither, or no fourth
  argument, and a `screen` entry gets `SCREEN` after its own words. arm64's
  entries all keep `gfxpayload=keep` and get no `SCREEN`.
- arm64 keeps its stock `$cmdline` quirks first (make-img.sh:456-460) and gets
  `SCREEN` only if PL1c passes (OQ13).

## Failure visibility

- **Esc** toggles the boot messages: two-step's in-splash console viewer when
  plymouth prefers it, otherwise the details view. The subtitle says so. What
  there is to see depends on OQ18: under `quiet loglevel=3` alone, systemd
  prints status only on errors and the kernel only errors, so the view would
  be nearly empty. PL1b, 2026-12-20: Esc opens the in-splash viewer and a
  second Esc returns; with `systemd.show_status=true` it lists systemd's
  `[ OK ]` lines and kernel errors; without it, only casper's noise and a raw
  `3008;start=…` line (systemd 261's OSC 3008 sequences, printed as text).
  The subtitle stays drawn over the log text. Still open: how to turn the OSC
  3008 output off, and one of five runs where the first Esc froze the
  spinner for about 4 s (no trace, cause unknown).
- **The initrd fails** (no medium, a bad squashfs): initramfs-tools'
  `scripts/panic` runs `plymouth quit`, and the panic shell is on a text VT
  (PL1b, 2026-12-20: a bogus `layerfs-path=` gave casper's panic shell on a
  text VT, the splash gone at about 10 s).
- **systemd fails** to reach the target: `emergency.service` and
  `rescue.service` quit plymouth first.
- **plymouth hangs or never quits:** `plymouth-quit-wait.service` has no
  timeout, and tty1's getty waits for it, so a stuck daemon would leave tty1
  dark for ever. No timeout is added to that unit: key-access holds
  `plymouth-quit.service` back for up to its 180 s (see "Hand-off"), and a
  short timeout would fail the unit on any slow boot. Nor can the console
  guard it, since getty@tty1 starts only after it. Nor can any systemd unit
  (PL10, F1): with the daemon stopped PID 1 blocks in a writev
  (`/proc/1/wchan` `wait_woken`; still answering at about 48 s, blocked by
  250 s in every run), and none of its timers or timeouts fires. The likely
  cause: plymouthd started with `--attach-to-session` takes the console's
  output (TIOCCONS) and a stopped daemon no longer reads it, so once that
  buffer is full a write of systemd's status lines to `/dev/console`
  blocks (the fd was not looked up). PL4's guard, `backotter-splash-guard.timer`
  (`OnStartupSec=240`), ran only after a manual SIGKILL of the daemon, and
  found nothing left to do. So the guard is a watchdog outside systemd, in
  the initrd: `stick/initrd/scripts/init-premount/backotter-splash-watchdog`,
  which make-img.sh puts in the appended cpio with its line before
  plymouth's in `scripts/init-premount/ORDER` (the init runs only what that
  file lists; the build checks the stock one has plymouth's line once), on
  `SCREEN` builds. It runs under the initrd's busybox sh right before
  plymouthd starts, does nothing without `splash` on the kernel line (the
  serial, safe graphics and plain entries), and
  otherwise leaves a background copy of itself that waits for a plymouthd
  (30 s; with none by then it logs that and ends), polls once a second and,
  if plymouthd is still running 240 s after the boot last got on ("The
  watchdog's 240 s", below), sends it SIGKILL (a SIGTERM stays pending on a
  stopped process) and logs why. It exits, within a second or two, once
  plymouthd is gone, and logs that too, so a healthy boot keeps nothing. It
  kills nothing but a process whose `/proc/PID/comm` is `plymouthd` and that
  is no zombie: the one `/run/plymouth/pid` names (following that file, should
  plymouth-start.service have started a new daemon), and, while it names none,
  every one there is ("A freeze at plymouthd's start", below). How it outlives
  the switch to the real root, where busybox's run-init deletes the initrd's files and `/proc`,
  `/run` and `/dev` move: once started it runs shell builtins only (`read`,
  `case`, `kill`, `echo`, arithmetic; it sleeps by `read -t 1` on a FIFO
  opened and unlinked before the switch), and checks first that they are
  builtins, and that `read -t` waits, or does nothing; its working directory
  is `/proc`, which stays valid when the mount moves, and it reads `uptime`,
  `PID/comm`, `PID/stat` (the pids by the shell's own glob),
  `1/root/run/plymouth/pid` (PID 1's root: the
  initrd's `/run` before the switch, the real root's after) and, before the
  switch only, `1/root/run/backotter-toram-progress` by paths relative to
  it; it writes only to the kernel log (`/dev/kmsg`, opened
  before, at level 4: in the journal and dmesg, not on a quiet console),
  never to the console, where it would block as PID 1 does. make-img.sh runs
  the initrd's busybox, by its own loader, to check those builtins (not on a
  host of another architecture, where the boot's own check is the only one).
  Nothing kills it at the switch: initramfs-tools and run-init kill no
  process, and the casper initrd has no systemd; so it needs no `@` in
  `argv[0]`, which only systemd's shutdown honours, and there it should go.
  The systemd side
  keeps no guard: after the kill PID 1 writes on, `plymouth-quit-wait`
  ends (its `plymouth --wait` returns once the daemon is gone), the consoles
  come up, and with the drop-ins below no plymouth unit is failed, so there
  is nothing to quit or clear (PL10's guard runs found nothing to do).
  PL1b ran the kill by hand on a stopped daemon: the console menu came 5.4 s
  after it, with 0 failed units.
  PL10, 2026-12-21: with the daemon stopped at about 25 s,
  `plymouth-quit.service` (the base's `-/usr/bin/plymouth quit`,
  `TimeoutSec=20`) timed out at 47 s and stayed failed after the kill: the
  `-` lets the client fail, but a client waiting on a stopped daemon never
  ends. `plymouth-read-write.service` (the same kind of call, the default
  90 s timeout) can fail the same way, and so can `plymouth-start.service`'s
  `ExecStartPost=-/usr/bin/plymouth show-splash` (the retest, stopped at
  about 10 s: "start-post operation timed out" after the kill, 1 of 2 runs;
  sysinit.target, which waits for plymouth-start, was reached only then). So
  all three get a drop-in, `60-backotter-stuck-splash.conf`, that runs the
  base's command under `timeout -k 2 15` (17 s at most, under either
  timeout), and the unit ends ok; the layer build checks the base's commands
  and timeouts are still the ones the drop-ins assume. A stopped daemon then
  holds only `plymouth-quit-wait.service`, the watchdog's job.
- **The watchdog's 240 s** (user, 2026-12-22). They first counted from
  power-on, so a run-from-RAM copy below about 3.5 MB/s, which runs in the
  initrd, lost its progress bar on a healthy boot. Now they count from the
  last of:
  - the kernel's start;
  - in the initrd, the RAM copy's last growth: a line in
    `/run/backotter-toram-progress` whose KIB is above every one before it
    (its first line counts too). A slow copy keeps its bar however long it
    takes. A new line alone is no progress: when the stick has died, cp hangs
    but the copy's loop goes on writing lines with the same KIB, and there
    the splash is cut 240 s after the last growth;
  - the switch to the real root, seen once, when PID 1's comm becomes
    `systemd` (systemd's main() names itself so at once; the initrd's PID 1 is
    `init`). key-access's 180 s and a margin fit after it. With another init
    (`init=`) the switch goes unseen and the first two count on.

  A plymouthd it had to kill in the initrd is replaced in the real root by
  `plymouth-start.service`'s, which may freeze for the same reason. So after
  a kill in the initrd, and only then, the watchdog stays on with no
  plymouthd running, for that next one, and ends with it, or 240 s after the
  switch.

  plymouth's client calls in the copy (`copy_live_to`: `--ping`,
  `change-mode`, `system-update`, `display-message`) have no time limit, and
  a client waits for a frozen daemon for ever. That stays so on purpose: it
  is how the watchdog sees the freeze. The loop's calls are in the
  background, so cp itself never waits for plymouthd; the loop hangs at its
  next call and its lines stop. The calls before and after cp are casper's
  own, so there the boot does wait, until the watchdog's kill ends the client
  and casper goes on (a unit test runs the copy that way). With limits on the
  calls the loop would go on writing lines past the freeze, and a frozen
  splash would last as long as the copy.

  Worst cases, for a plymouthd that freezes (each plus the poll's second or
  two; "the kill" is when the text consoles or the next splash take over):

  | It freezes | The kill, at the latest |
  |---|---|
  | while it starts, in init-premount/plymouth (its own set-up, or `show-splash`) | 240 s of uptime: the initrd waits for it |
  | in the initrd after that, no copy or before it | 240 s of uptime: the initrd waits for it, at the latest in init-bottom/plymouth's `update-root-fs` (no time limit), just before the switch (casper's `--ping` before a copy). Only a freeze after that call counts from the switch: about 255 s on a usual boot, under 480 s of uptime on any |
  | during the RAM copy, which runs on for over 240 s more | 240 s after the freeze (the loop's last line); the copy goes on without its bar |
  | during the RAM copy, which ends sooner | 240 s after the copy's end (the line after cp counts, and casper then waits): under 480 s after the freeze |
  | after the copy, before the switch | 240 s after the copy's end (`update-root-fs` waits, as above), or 240 s after the switch for a freeze after that call: under 480 s after the freeze |
  | after the switch | 240 s after the switch |
  | a second one, `plymouth-start.service`'s after a kill in the initrd | 240 s after the switch |

  Not covered: after the switch nothing but the switch counts, so a healthy
  splash still up 240 s after it (a boot not from RAM, on a stick so slow that
  systemd needs that long) is cut off all the same, and the boot goes on in
  text.

  A freeze at plymouthd's start: init-premount/plymouth runs `plymouthd`, then
  `plymouth --show-splash`, and the init waits for both. Until 2026-12-22 the
  watchdog's line in ORDER came after plymouth's, so a daemon that froze there
  left it unstarted, for ever (in QEMU, 6 of 6 such boots were still in the
  initrd after about 506 s, when the test ended the freeze). Now it comes first
  and looks for the daemon (3 of 3 went on after the kill at 240 s). Until the
  kill the screen keeps GRUB's menu, "Booting in 0 s". plymouthd forks, and the
  parent waits until the child has set itself up, listens on its socket and, last, has
  written the pid file. So a freeze in between leaves two processes with the
  comm `plymouthd` and no pid file: the watchdog finds both by their comm and
  kills both (killing the parent alone would let the script go on to a
  `show-splash` that waits for the child). After a kill the client ends
  (`unexpectedly disconnected`, or no daemon to connect to), and the init goes
  on.
- **A unit failed** during a quiet boot: the messages were under the splash.
  RT13's launcher shows one more line on its first-notes screen when
  `systemctl --failed` is not empty, "Boot problems: N failed units (tty2:
  systemctl --failed)", and that line alone is enough to show the screen
  (OQ12). PL7, 2026-12-20: the menu's status screen shows it too, since the
  notes say that "menu" in bko-rescue's shell shows them again.
- **A PC thermald can't manage** (2026-12-28, seen on the A100): the base's
  `thermald.service`, Intel's heat daemon, failed there, so a healthy PC said
  "Boot problems: 1 failed unit". By its source (2.5.12, Ubuntu 26.10's),
  thermald ends with status 1 on a PC that is no laptop or tablet, or has no
  usable sensors; systemd then starts it again until the start limit, and it
  stays failed. But it also ends with 1 on some laptops it can manage, to be
  started once more without its adaptive mode, so status 1 can't just count
  as a success. A drop-in, `thermald.service.d/60-backotter-unsupported-pc.conf`,
  counts its ends with 1 (`/run/backotter-thermald`) and skips the next start
  after two: the unit is then inactive, not failed. The cost: two ends with 1
  for another reason (another thermald runs, its directory in `/run` can't be
  made, it loses its D-Bus name) are not reported. A crash still is, and so
  is every other failed unit. The layer build checks the drop-in where the
  base has thermald (Ubuntu 26.04's arm64 has none).
- **Low RAM:** casper's warnings vanish under `quiet`, but
  `/run/backotter-lowmem` already makes the console say "low-RAM mode"
  (the launcher's RAM line), and the copy patch also sends a `plymouth
  display-message`. That holds for both ways a boot runs from the stick:
  the low-RAM mode (`bko.lowmem`, `bko.lowmem=auto` under 3.0 GiB) and a
  run-from-RAM entry whose copy does not fit (casper's own MemFree + Cached
  test, whose "Not enough free memory" warning `quiet` hides). PL10 found
  the second sent nothing (F3); the patch now shows the console's own line,
  "Not enough RAM to copy the stick: running from it; leave it plugged in".
- **key-access** writes its notes to stderr, so to the journal
  (key-access:81, :178, :230, :237), and the remote-access text to
  `/run/backotter/remote-access`, which the console shows (its first notes).
  That text says "at the address above", so the first notes show the PC's
  addresses above it (2026-12-28; before, only the menu's status screen did),
  or "no IPv4 address yet". Then a job looks again each second and draws the
  screen again once there is one. The wait stays 8 s in all, one `read`: in a
  loop of `read -t 1`, bash lost an Enter now and then.
  None of it needs the VT, so the splash hides nothing there.
- **The plain boot stays visible:** "BackOtter menu (safe graphics)" boots
  with no splash and no `quiet`, and the serial entries show everything on the
  serial line. GRUB's `e` still edits any entry.

## Run from RAM: the copy's progress

The copy is ours: make-img.sh's `copy_live_to` patch (:659-760) runs the
squashfs copy in the initrd, after `init-premount/plymouth` started the
daemon, so the splash is up during it.

The patch gains, around its `cp -a` (:745):

1. If `plymouth --ping` answers: `plymouth change-mode --system-upgrade`.
2. In the background, every second (`sleep 1`; busybox may not take
   fractions): `du -sk` of the target, against the raw sum of the squashfs
   files and `.disk` (not the patch's `size`, which adds 5%, `s + int(s / 20)`,
   so the bar would stall near 95%), then `plymouth system-update
   --progress=$pct`, and one line to `/run/backotter-toram-progress` for the
   tests.
3. After the copy: stop the loop, `plymouth system-update --progress=100`,
   `plymouth change-mode --boot-up`.

As built (PL5): the loop's percent is capped at 99 until the copy is done,
and each line of `/run/backotter-toram-progress` is `UPTIME KIB TOTAL_KIB
PERCENT`. The splash watchdog reads the KIB ("Failure visibility"). The last
line says 100 only when `cp` succeeded: a failed copy (a
full tmpfs) ends the bar and the file on its real percent, and casper goes
on as stock casper does. That last line's KIB stays a few KiB under
TOTAL_KIB, since `.disk` is copied after the block. The prototype's 1 s
sleep after 100% is not in it.

The theme's `[system-upgrade]` section: `Title=Run from RAM`,
`SubTitle=Copying BackOtter into memory`, `UseProgressBar=true`,
`ProgressBarShowPercentComplete=true`, `SuppressMessages=false`.

PL1b, 2026-12-20: `change-mode --system-upgrade` and `system-update
--progress` drive the bar, also in a real RAM copy on a stick throttled to
40 MB/s. The "N% complete" text is drawn as the message line under the bar,
and with PL1b's bar at .78 and title at .85 it overlaps "Run from RAM".
Title and bar alignment are global keys, not per mode (plugin.c:740-777). So
the theme puts the bar higher, at `ProgressBarVerticalAlignment=.66` (the
spinner is hidden in that mode). PL5's QEMU screendump at 1280x800, a copy
from a stick throttled to 40 MB/s at 42%
(`/Users/mchobbit/backotter-work/plymouth-PL5/04-toram-bar-40MBps-42pct-t20.png`),
shows the bar and "42% complete" clear of "Run from RAM"; PL10's
screendumps check the other sizes.

Without plymouth (serial entries) nothing changes: no loop, no new text on the
serial line, so the serial regexes see exactly today's stream. In low-RAM mode
there is no copy and no mode switch. PL1b, 2026-12-20: `du -sk` on tmpfs takes
10-50 ms with busybox (10-20 ms with coreutils), fast enough at one call a
second.

Plymouth's shadow buffer (about 33 MB at 4K) is resident when the copy's
`MemFree`+`Cached` fit test runs. That matters only at the edge; PL10's
low-RAM splash boot measures it.

## Hand-off to the console on tty1

- Ordering is already right: `getty@tty1` is `After=plymouth-quit-wait.service`.
- `backotter-key-access.service` gains `plymouth-quit.service` in its
  `Before=`, so the splash stays up while key-access copies the stick's
  settings (up to its 180 s limit), instead of a dark text VT. It is our own
  unit, so no drop-in is needed; ordering against a unit that is skipped (no
  `splash`) is harmless. getty@tty1 is already after key-access, so this
  delays the console by nothing.
- `plymouth quit` (not `--retain-splash`): fbcon redraws tty1 anyway, and the
  launcher clears it at once. What can flash between the two is tty1's old
  text, which `quiet loglevel=3` keeps to almost nothing; the launcher's
  `dmesg -n 1` keeps the kernel off it afterwards. PL1b, 2026-12-20: after
  the quit the screen is plain black for about 4 s (UEFI 23-27 s) while the
  getty and the console start, where today's text boot keeps scrolling. Still
  open: whether `--retain-splash` is better there (not tested); PL10's
  screendumps show it again.
- The DRM hand-over (simpledrm to a native driver) can blink during the splash.
  Accepted: drivers keep loading (rescue-ram.md). A driver that then finds no
  display leaves the screen dark: the next section.

## No display found: the picture is turned on

Built 2027-01-02 on branch `feat/rescue-force-screen`, changed the same day
after a review; in no image yet.

**The fault.** GRUB and the splash show on the firmware's picture
(simpledrm). Then the PC's own graphics driver loads, takes the screen over
and looks for displays itself. On the testbed g3 (GMKtec NucBox G3 Pro, i915)
it found none, about 20 s into the boot: both HDMI ports said `disconnected`,
with no data from the monitor (a 0-byte EDID), and the kernel logged "Cannot
find any crtc or sizes". The monitor was plugged in and said "No signal".
Any user's PC can have this.

**The fix.** The kernel lets root say that a port has a display:
`echo on > /sys/class/drm/CARD-PORT/status`. With no data from the monitor it
sends 1024x768. `/usr/lib/backotter/force-screen` does that.

What it will do:

- It looks when a graphics card appears and when a display comes or goes
  (`62-backotter-force-screen.rules` starts `backotter-force-screen.service`).
  So a driver that loads late is seen too.
- When no port of any card has a display, it waits 3 s, lets udev finish
  loading drivers ("Another graphics card", below), makes the kernel look
  again at every external port (`detect`), and waits 2 s. On a PC with a
  DisplayPort it waits 5 s more. Each change starts the wait anew.
- If there is still no display, it turns on every HDMI, DVI and VGA port of
  every card.
- Then it looks which of them really send a picture (`enabled`), once that has
  been the same for 3 s (25 s while one is dark: see "More ports than
  pictures") and the splash, which has the display until it ends, is gone.
  Ports without a picture go back to `detect`, the kernel's normal
  detection ("More ports than pictures", below). One line in the journal names
  the ports with a picture: "No display was found: the picture was turned on
  at ...". If no port has one within 300 s, all go back, and the line says so.
- It keeps a list of its ports (`/run/backotter-screen/forced`). When a port
  that is not on the list gets a display and keeps it for 3 s, it puts its own
  ports back to `detect` and logs one line. A port of its own whose monitor
  gave its data (EDID) stays on: detection doesn't find that monitor, so it
  could go dark.
- A port that is lit keeps its picture. Only if one of its ports has a
  monitor's data and is dark do its ports without data go back to `detect`, to
  make room for that one. It looks at this after turning ports on, and at
  each later event, each time with the same wait of 25 s.
- It turns each port on once per boot at most.
- Once a display was found and stayed, it does nothing more until the next
  boot: detection works on that PC. Unplugging that monitor later turns
  nothing on.

What it won't do:

- It changes nothing when any display is connected, a built-in panel or a
  virtual machine's screen included. While the firmware's picture is still up
  (simpledrm, efidrm or vesadrm: a port of type `Unknown`), it does nothing
  either. So safe graphics (`nomodeset`) is unchanged.
- It changes nothing when a port's state is `unknown` after the new look. The
  kernel lights such a port when none is `connected`, and turning on another
  one would take that picture away. Before the new look `unknown` can also mean
  that nobody has looked yet, so there it doesn't count.
- It never turns on DisplayPort (below), built-in panels (eDP, LVDS, DSI), TV
  outputs, Writeback, Virtual or other ports.
- It does nothing with a serial console on the kernel's command line (any
  `console=` that isn't a `ttyN`): whoever chose that entry has a console, and
  such PCs often have no monitor.
- It does nothing with `bko.no-force-screen` on the kernel's command line (in
  GRUB: `e`, then add the word to the `linux` line).
- It never delays the boot, the consoles or ssh: nothing is ordered after the
  unit. It is no `oneshot`, since its wait would then be a job, and tty1's
  getty (`Type=idle`) waits up to 5 s for jobs.
- An error in it doesn't show as a failed unit, with one exception. If the
  graphics driver hangs while the script writes to its port, systemd can't
  stop the script. At the next event, or at shutdown, it gives up after its
  stop time (`TimeoutStopSec=20`, then again after the kill). The unit then
  counts as failed, and a shutdown takes that much longer.
- It writes nothing to a disk, and nothing in a restore's output changes: only
  `/sys` and `/run/backotter-screen`, both gone at the next boot.

**DisplayPort.** HDMI, DVI and VGA send a picture whether or not anyone
answers. A DisplayPort output must first agree with the monitor on speed and
lanes (link training, over the AUX channel). A monitor the PC can't see
doesn't answer, so turning the port on would rarely help. It can also harm
(Linux 7.3's source):

- i915 gives one socket two ports, `DP-n` and `HDMI-A-n`, and refuses a
  setting in which both are on (`check_digital_port_conflicts`). HDMI could
  then stay dark as well. A passive DisplayPort-to-HDMI adapter is covered on
  such a PC through its `HDMI-A-n`.
- amdgpu gives a DisplayPort turned on without a monitor a virtual signal
  (`amdgpu_dm_emulated_link_detect`), so nothing leaves the socket.

On a PC with DisplayPort only, it logs that and does nothing.

**`on` or `on-digital`.** On DVI-I and HDMI-B, `on` means the analogue output
(nouveau, radeon), so these get `on-digital` (the kernel's
Documentation/fb/modedb.rst). All others get `on`. A VGA monitor on a DVI-I
adapter is therefore not helped.

**More ports than pictures.** A graphics chip can send only so many pictures
at once (its pipes, or CRTCs): often two or three. If more ports are on, the
kernel leaves one dark, and at equal terms that is the first one. If that were
the port with the monitor, or the one where somebody plugs it in, it would
stay dark, and the kernel would no longer look there. So the dark ones go
back to normal detection. The number of pipes isn't asked for beforehand: only
debugfs has it without a program of our own, and a port may also be limited to
some of the pipes. `enabled` gives the result itself.

A port can also be dark for a while only. The kernel lights it in the
background, and if its lock is taken at that moment, it tries again 10 s later
(`output_poll_execute`). On g3 that happened in 7 of 70 tries, so there the
picture can come 10 s late. So a dark port counts only after 25 s.

A monitor plugged in later at a port that went back can stay dark for 3 to 4 s
while the other ports use all the pipes: only when it has been there for 3 s do
they go back.
One plugged in at a dark port during the 25 s stays dark until they
are over, so about 30 s in all; an event in that time starts the 25 s again,
and a late kernel adds 10 s.

**A monitor plugged in or switched on later.** A port that is turned on
reports `connected` whatever is plugged in. From Linux 7.3's source, the kernel
then tells nobody when a monitor is first plugged in there:

- its regular check skips the port (`output_poll_execute`);
- i915 reads the monitor's data again when the hardware reports the plug, so
  `edid` in `/sys` is right from then on, but it sends no event, since the state
  is `connected` before and after (`intel_hotplug_detect_connector`);
- amdgpu sends its event only for ports that are not turned on
  (`handle_hpd_irq_helper`).

The script doesn't ask again and again instead: each time the kernel would
have to read from every port, and the gain is small, since every port left on
already sends a picture. So:

- On a port that was left on, a monitor shows the picture at once, at 1024x768,
  and it stays at that.
- On any other port, DisplayPort included, detection works, and the monitor
  gets the picture, but the text console keeps at most the size it had, usually
  1024x768, until the next boot ("Known limits").
- By hand: `/usr/lib/backotter/force-screen --release` puts all its ports back
  to `detect`, and it then does nothing until the next boot. `echo detect`
  into one port's `status` does it for that port.

**The 5 s more with DisplayPort.** A DisplayPort monitor may drop off for some
seconds when the driver sets up its link again. If it comes back after the
picture was turned on elsewhere, its console stays small until the next boot.
On a PC like g3 but with a DisplayPort, the screen is dark 5 s longer. That is
the smaller harm. No wait is long enough for a monitor that is switched off.

**Another graphics card.** The first card with a picture keeps the text
console. If the picture were turned on at the processor's own graphics while
the driver of a second card, with the monitor, is still loading, the console
would stay on the wrong card. So the script waits until udev is done:

- up to 30 s;
- if udev is still busy, and a graphics card on the PCI bus has no driver's
  ports yet, up to 170 s more (udev ends a stuck job after 180 s);
- if that isn't enough and the card still has none, it does **not** turn the
  picture on, and logs that. The card's driver, if it comes, starts it anew.

If udev is busy with something else, a failing disk for instance, 30 s is all.

**A PC with no monitor at all** gets its ports turned on as well: nothing can
tell it from g3. That costs a picture of 1024x768 in memory and a little
power.

**Known limits.**

- amdgpu, from its source, sends a virtual signal when it can read no data
  from the monitor at all (`create_fake_sink`). Such a PC probably stays dark,
  and the journal's line may still say that the picture was turned on. Safe
  graphics is the way out there.
- A monitor found after the picture was turned on, on a port with normal
  detection, keeps a text console of at most the first picture's size, usually
  1024x768, until the next boot. The kernel makes that picture once and only
  fits later monitors to it (`drm_fb_helper_hotplug_event`). On a larger
  monitor the console can be used, but it isn't sharp or doesn't fill the
  screen.
- A PC with g3's fault and fewer pipes than ports stays dark if its monitor is
  on a port that had to go back: detection doesn't find it there.
- A port that gives data but never lights, such as a VR headset's, makes the
  lit ports without data go back after 25 s. On a PC with g3's fault the screen
  then stays dark until the next boot.
- A port wrongly reported as connected (some PCs have a built-in panel's port
  with no panel) counts as a display, so nothing is turned on.
- A graphics card that appears after the picture was turned on, such as a USB
  one: its monitor is found, but the text console probably stays on the first
  card (not tried).

**Tried on g3, 2027-01-02**, in the running rescue system, with the files in
`/run`. After `detect` both ports said `disconnected`, no modes. By the rule
and the unit both were `connected`, `enabled`, 1024x768, and stayed so, in 55 of
55 tries: after 5.2 to 5.3 s in 49, and 15.4 to 15.7 s in the 6 where the
kernel was late ("More ports than pictures"). One port
taken for a real display, and `--release`, gave `detect` back. Not tried: a
whole boot with it, so not the splash either; a card with more ports than
pipes (g3 has two ports and three pipes); a monitor that gives its data; other
drivers than i915; other PCs.

**Tests.** `testvm/test2/tests/test_force_screen.py` runs the script on a fake
`/sys/class/drm` for each promise above, checks the unit, and works the rule
out for each kind of event.

checks.sh's `force-screen` checks that an image has the script, the unit and
the rule, and that no port was turned on. That second part proves little:

- Most image tests boot with a serial console, where the script leaves at
  once. The check's line says so.
- On the boots with a splash it does look, and must have found QEMU's display.
- QEMU's cards always have a display, so QEMU can't show it acting.

On an image from before this (i20261231, say) the check says "skipped" and
passes. It knows one by having none of the three files. An image with only
some of them fails.

## Hand-off to the GUI (later, not built here)

For whoever builds the cage entry (ui.md:134-147), the pattern GDM uses:

- the unit: `Conflicts=plymouth-quit.service`, `After=plymouth-quit.service
  plymouth-start.service systemd-user-sessions.service`,
  `OnFailure=plymouth-quit.service`;
- `ExecStartPre=plymouth deactivate` (cage needs DRM master on the simpledrm
  card), then `plymouth quit --retain-splash` once the first frame is up, with
  a 20 s timeout;
- the GUI's colours already match the splash's (#1F2937), so the change is
  small;
- the GUI's "safe graphics only" rule (ui.md:138-140) is about the GUI; on a
  splash entry a native driver may have replaced simpledrm by then (OQ19).

ui.md points here ("The hand-off from the splash", PL9).

## Shutdown and reboot

- The console's backup result uses `systemctl poweroff` or `reboot`
  (console:132-152): on a splash boot, plymouth's shutdown units show the
  `[shutdown]` or `[reboot]` section (logo, spinner, title "Shutting down" or
  "Restarting"), `SuppressMessages=false`, Esc as at boot. PL1b saw the
  shutdown splash draw.
- After a restore PASS the console uses sysrq (console:183-190, :220-225),
  bypassing systemd: no shutdown splash there, and that is fine.
- There is no casper "remove the medium" prompt to keep: casper is not in the
  base, so casper-stop never runs in the image (see "Today").

## GRUB theme

The menu head (make-img.sh:441-453 and the blocks after it) becomes, in
outline:

```
set timeout=...
set default="..."                      (the 64-byte field, unchanged)

loadfont unicode
set menu_color_normal=white/black      (kept: the text menu on serial and the fallback)
set menu_color_highlight=black/light-gray
export menu_color_normal
export menu_color_highlight
export bko_test_args                   (empty; set only by the QEMU tests)

SERIAL_CFG                             (unchanged: terminal_output console serial)
PIN_CFG, the stock $cmdline
BOOT_ENV_CFG                           (its load_env also reads bko_menu)

amd64 only:
if [ "$grub_platform" = "pc" ]; then insmod vbe; insmod png; insmod jpeg; insmod gfxmenu; insmod gfxterm_background; fi
set gfxmode=auto
set bko_design_dir=
if [ -z "$bko_design" -o ! -f "$prefix/themes/$bko_design/theme.txt" ]; then set bko_design=hello; fi
if [ "$bko_menu" != "text" -a -f "$prefix/themes/$bko_design/theme.txt" ]; then
    if loadfont unicode; then
        if terminal_output --append gfxterm; then
            terminal_output --remove console
            set bko_design_dir=$prefix/themes/$bko_design
            background_image "$bko_design_dir/terminal.jpg"      (if it is there)
            set theme=$bko_design_dir/theme.txt                  (options.txt if an icon is missing)
            export theme
        fi
    fi
fi
export bko_design_dir

the $bko_entry line                    (still last)
```

- `set timeout=` stays the first such line, and the default field and entry
  syntax are untouched, so `menu_timeout`, `default_patches` and
  `ENTRY_HEAD`/`ENTRY_ID` (boot-test.py:338-341, :723-775) still hold.
  `SERIAL_CFG` and `SERIAL_KEYS` are untouched: gfxterm changes outputs only,
  and the boot.env branch's `terminal_input console` still decides the keys.
- The block comes after `BOOT_ENV_CFG` so that a stick's `boot.env` can say
  `bko_menu=text` (OQ16). `load_env` already takes named variables only
  (make-img.sh:348), so the line gains one name.
- `export theme`, because submenus see only exported variables
  (make-img.sh:449-451): without it "Other Options..." would drop to text
  (PL1a, 2026-12-20: seen on UEFI+SB, UEFI and BIOS).
- Under Secure Boot only built-in modules are named, and the `insmod` lines
  run on BIOS only. `all_video` is never named on EFI.
- **Designs.** Each directory in `stick/grub/themes/` is one design, and every
  image has all of them. `GRUB_DESIGN` in make-img.sh, one line, says which
  one the menu shows; GRUB has the name in `$bko_design`. Nothing sets that
  variable earlier today. If something does one day and names a design that
  is not in the image, the block takes `GRUB_DESIGN`'s. If that one is
  missing too, the menu is plain. How a user will choose a design is not
  decided ("Open questions", OQ21). The next points are about Golden River;
  "Hello" and "Origami" below say what is different there.
- **The first screen** (theme.txt). GRUB can load no smooth font under Secure
  Boot, so each row is a picture, with its icon and its words. GRUB finds it by
  the entry's class: `--class restore` gives `icons/restore.png`. The
  entry's title stays as it was, for the serial line, the plain menu and the
  tests; the theme moves it out of the screen (`item_icon_space`). So an entry
  with no picture would show nothing. Two things prevent that: make-img.sh
  refuses to build without the three pictures, and the menu's head takes
  options.txt, which shows titles, when one is missing on the stick, or all of
  them. (A design with the file drawn-rows.txt, such as Hello or Origami, is
  not asked for them: its rows are other pictures.)
- **Sizes.** GRUB scales the background picture to the screen, but not the
  rows, and a theme can't ask for the screen's size. It can calculate, though:
  a box as high as `700%-7620` is tall on a screen of 1270 lines and has no
  height on a smaller one, and the same works for the width. theme.txt has the
  menu six times, each in such boxes, and one of them shows. Its comment has
  the arithmetic.

  | Screen's lines | Screen's columns | Rows | Key line |
  |---|---|---|---|
  | 480 to 622 | any | 50% | 75% |
  | 627 to 800 | 790 and more | 75% | 100% |
  | 805 to 1252 | 790 and more | 100% | 100% |
  | 1270 to 4320 | 1336 and more | 175% | 175% |
  | 627 to 4320 | up to 782 | 50% | 75% |
  | 1270 to 4320 | 790 to 1314 | 100% | 100% |

  The last two rows are for upright and other narrow screens. From 600x480 up,
  exactly one menu shows, whole, at every size. test_grub_theme.py checks that
  for each height and for several shapes.

  One thing GRUB's arithmetic can't do is to end a size sharply. On 623 to 626,
  801 to 804 and 1253 to 1269 lines, the menu stands too high: the rows by 193
  lines at most, the key line by 442. The rows may then cover the greeting,
  and the key line may meet the countdown or the card of "Other Options...".
  On 783 to 789 columns (from 627 lines) and 1315 to 1335 columns
  (from 1270 lines), both stand too far left (by 262 columns at most). We know
  of no screen of such a size.
- **Upright screens** show less of the picture's width. At 9:16 (1080x1920)
  the line "Take your time. We'll do this together." loses half of its first
  letter and all of its last one. At 10:16 (800x1280, 1200x1920) it is whole.
- **Other Options...** has a theme file of its own, options.txt: a light card
  with the entries' titles in Unifont 16. All 11 entries show at 640x480. The
  submenu sets `theme` for itself, and GRUB forgets that at Esc, so the first
  screen comes back with its own look.
- **The countdown** ("Starting in 3 s") is a small plate above the key line.
  It shows only when GRUB counts down, so a release image shows none until a
  stick's boot.env sets a time.
- **gfxterm's window**: after Enter GRUB shows gfxterm's own window for a
  second or two while it loads the kernel and initrd, and for `c` and `e`. By
  default it is a black box in the middle of the screen (PL10 F4). Now it is
  the whole screen, with terminal.jpg, the same river after dark and out of
  focus, as its background (`background_image`, from gfxterm_background,
  which is built into the signed grubx64.efi and is in the ISO's `i386-pc`).
  It has no border: with one, GRUB shrinks the window at 640x480 and the
  sunset shows around it.
- **Hello.** Its menu is laid out by `stick/art/hello_layout.py`, which writes
  all its theme files:
  - *Sharp words.* GRUB makes pictures larger or smaller, but not well. So
    each picture with words is drawn for each size it shows at: 50, 75, 100,
    133 and 200 per cent. The words are plain pictures, which GRUB does not
    draw again after an arrow key. Only the honey bar behind them moves.
  - *Sizes.* The canvases are Golden River's. Exactly one menu shows, whole,
    at every size from 600x480 up:

    | Screen's lines | Screen's columns | Menu | Where |
    |---|---|---|---|
    | 480 to 622 | any | 50% | left |
    | 627 to 864 | 798 and more | 75% | left |
    | 871 to 1252 | 798 to 1258 | 75% | left |
    | 871 to 1252 | 1277 and more | 100% | left |
    | 1268 to 1700 | 1310 and more | 133% | left |
    | 1723 to 4320 | 2534 and more | 200% | left |
    | 627 to 4320 | up to 790 | 50% | middle |
    | 1268 to 1700 | 798 to 1290 | 75% | middle |
    | 1723 to 4320 | 798 to 2400 | 100% | middle |

    The key line has no room beside the paw on some nearly square screens. So
    it is smaller there: at 1268 to 1700 lines and 1310 to 1700 columns; and
    at 871 to 1252 lines and 798 to 1258 columns, where it also leaves out "e"
    and "c" (both keys still work). In the last menu of the table it is in the
    middle under the upright picture, and at the left beside the wide one.

    Between two of these sizes (for example at 623 to 626 lines, or 1259 to
    1276 columns) the menu shows, but not in its right place. We know of no
    screen of such a size.
  - *Every shape.* Wide screens show the middle of one picture, 21:9, with the
    otter at the right. On narrower ones the card covers an ear and a cheek, but
    never an eye, the nose or the mouth. Upright screens show a second
    picture, with the otter below the menu. Some shapes are not solved so
    well. Upright screens with fewer than 1268 lines and 798 or more columns
    (810x1080, 864x1152, 900x1200) keep the wide picture, and show a bit less
    than half of the face. So do 1920x2160 and 2560x2880, with about half of
    it, and square screens, with about 60 per cent. The menu and the key line
    are whole and readable on all of these. On screens wider than 21:9 GRUB
    enlarges the picture and cuts its top and bottom. The ledge is then out of
    sight at 32:9 and the key line stands on the wall. No letter is lost.
  - *Two strips of wall.* A menu that is switched off still has 32 lines or 32
    columns, with its pictures pressed into them. Two strips of plain wall,
    at the top and at the left, cover that. So the wall has one colour from
    left to right, and every menu keeps 32 pixels free on those sides.
  - *Rows that are pictures.* "Other Options..." has the same look, with 11 rows
    under UEFI (options-efi.txt) and 9 under BIOS (options-pc.txt). The words
    are drawn, so they could become wrong when the menu changes: another
    serial port, or other firmware entries from Ubuntu. Each file
    therefore lists the titles it shows, and make-img.sh compares them with the
    menu it has just written. An entry whose title it can't read counts as
    different. If the list in options-efi.txt or
    options-pc.txt is different, make-img.sh warns and leaves that file out.
    The submenu then takes options.txt, which shows GRUB's own titles in
    Unifont 16. If theme.txt's list is different, the build stops. Any design
    can have such files: Golden River could too, and has none so far.
  - *After Enter* it is evening: the same wall and ledge, dark, with the soft,
    warm light of a lamp where the otter was. The left side is nearly the
    splash's #1F2937, so the step from the light menu to the splash is a calm
    one. The otter is not there: in the first version its face, dark and out of
    focus, seemed to stare. GRUB stretches this picture on upright screens, and
    nothing in it has a shape that this could spoil. The light must stay warm
    and clearly lighter than the left side: that is how `boot-test.py` tells
    this screen from the splash.
  - *The countdown* is at the top right.
  - *Cost* (one KVM host, 2026-12-27; the old blue-grey theme in brackets).
    The menu is on the screen 0.6 to 0.8 s later than with the old theme:
    1920x1080 under UEFI 2.8 s (2.2 s), BIOS 1.3 s (0.7 s); 3840x2160 with the
    disk at 5 MB/s 3.7 s (2.9 s), BIOS 2.0 s (1.2 s). An arrow key takes 0.4 s
    (0.3 s). Esc from "Other Options..." takes up to 2.5 s (0.7 s; Golden River
    1.4 s), since GRUB then loads both theme files again. The design adds
    about 1.5 MB to the image, Golden River 0.65 MB.
- **Origami.** Its menu is laid out by `stick/art/origami_layout.py`, which
  writes all its theme files. What it takes from Hello is imported from
  `hello_layout.py` and `hello.py`: the sharp words in five sizes, the rows
  that are pictures with their lists of titles, and the explanations under the
  titles. This is different:
  - *One picture for every shape.* The desktop picture is as tall as a 9:16
    screen (1920x3414). GRUB makes it as wide as the screen and cuts the top and
    the bottom evenly. So every screen from 16:9 to 9:16 shows the whole otter,
    square ones too. Taller screens show stars above and paper water below.
    "Other Options..." has a second such picture, with the otter further left, so
    that it looks out from behind the sheet.
  - *Sizes.* Each size starts at a number of lines and columns and has no end.
    So several can be on at once. The largest is painted last, on a plate of
    plain ground that hides the others. There is no screen between two sizes. On
    the first screen GRUB loads each picture once. "Other Options..." names the
    pictures of its larger sizes twice, for wide and for upright screens, and
    GRUB loads them twice.

    | From lines | From columns | First screen |
    |---|---|---|
    | 400 | any | 50% |
    | 704 | any | 75% |
    | 871 | 780 | 100% |
    | 1268 | 1040 | 133% |
    | 1790 | 1500 | 200% |

    "Other Options..." needs more room, so its sizes start later
    (`OPTIONS` in origami_layout.py).
  - *What a size that is off leaves.* Hello's switched-off menus leave 32 lines or
    columns. Here a further canvas makes that one line or one column. Plain
    ground covers the line. It covers the column only as far as just below the
    middle of the screen, above the hills, or it would be a dark line over them.
    The rest of the column shows nothing on the first screen, in the plain list
    and, on usual screens of 4:3 and wider, in "Other Options...". On narrower
    screens "Other Options..." has a line there, one point wide, in the grey of
    its sheet. At a few widths that no screen we know of has (1503
    columns, for example), up to 31 columns show at the left edge.
  - *The selection lies over the words.* The words stand on plain ground, so their
    pictures need no transparency and can have a palette: one byte a point
    where Hello has four. The selected sheet is nearly white at about a sixth of
    full strength, and lies on top. White words stay white.
  - *After Enter* the same land is dark, in the tint of the splash's #1F2937, with
    large folds and the hills. No otter is in it: nothing looks out of the dark.
  - *The countdown* is a paper tab in the middle of the top edge.
  - *Cost* (one KVM host, 2026-12-27; the old blue-grey theme and Hello, measured
    in the same hour, in brackets). The menu is on the screen 0.2 to 0.7 s later
    than with the old theme, Hello's 0.5 to 1.1 s: 1024x768 under UEFI 2.4 s
    (2.2 s, 2.8 s), BIOS 1.0 s (0.8 s, 1.5 s); 3840x2160 under UEFI 2.8 s (2.4 s,
    3.2 s), BIOS 1.5 s (0.9 s, 2.0 s). At 1920x1080 an arrow key takes 0.4 to
    0.6 s, as in Hello, and Esc from "Other Options..." 1.5 s under UEFI and
    1.9 s under BIOS (0.7 s, 2.4 s). At 3840x2160 Esc takes 2.4 to 2.9 s (1.2 s,
    3 to 4 s). The design adds about 0.75 MB to the image.
- **The pictures** come from `stick/art/make-grub-art.py`, which needs cairo,
  numpy, Pillow and the fonts Quicksand and Lato (both under the SIL Open Font
  License 1.1; only drawn letters ship, no font). No image build runs it. The
  pictures are committed with their digests (`stick/art/NAME.sha256`), and
  `make-grub-art.py --check` compares the two with Python's standard library
  alone.
- The theme names only "GNU Unifont Regular 16", the memdisk font every boot
  has (PL1a). No `.pf2` of our own: under SB it would fail to load, and the
  build host has no `grub-mkfont` (grub-common is not installed there).
  One look on every boot. PL1a: a theme and its PNGs load from the ISO
  tree under SB, with the same pixels on UEFI+SB, UEFI and BIOS.
- **Fallback:** if the font does not load, or `terminal_output --append
  gfxterm` fails, no theme is set and the plain menu shows as today. PL1a,
  2026-12-20: a failed `--append` returns an error (commands/terminal.c:
  145-163); on a BIOS without `vbe` it prints one line, `error: no suitable
  video mode found.`, then today's menu in VGA text. A bad `gfxmode` can't
  make it fail, since gfxterm appends `;auto` (gfxterm.c:384-392); on EFI only
  a firmware with no GOP could, which QEMU can't show (still open). While
  `console` and gfxterm are both active, gfxterm clears to black and draws one
  clean copy. But a missing theme.txt, a missing PNG or a bad PNG is not
  silent: GRUB prints the error and "Press any key to continue..." for up to
  10 s, then the plain menu, at every menu level (normal/menu.c:400-430,
  :63-76). So the block runs only when the design's theme.txt exists
  (PL1a: then the plain menu comes at once, with no error and no wait), and
  make-img.sh checks every design's pictures ("Make-img.sh's checks").
- **`$prefix`:** after ESP_CFG it is `($root)/boot/grub` on the ISO 9660
  (make-img.sh:294-296), so the theme path works. When ESP_CFG falls back to
  `$cmdpath/grub.cfg` (make-img.sh:314-315), `$prefix` stays on the ESP, the
  theme file is missing, the `-f` test skips the block and the menu is plain
  at once. That is acceptable. (That fallback was not booted for real in
  PL1a; its missing-theme and guarded outcomes were.)
- **Serial** gets the text menu next to the themed one on screen, on COM1
  through GRUB's own serial terminal. A firmware's own redirection does not
  (see "Facts", OQ16).
- **BIOS:** `insmod vbe` from the ISO's `i386-pc` and `gfxpayload=keep` on
  the `SCREEN` entries hand the kernel a VBE framebuffer, which sysfb turns
  into simpledrm, so BIOS screen boots get the splash too (OQ8). Every other
  entry sets `gfxpayload=text` on BIOS ("Kernel line per entry"). PL1a,
  2026-12-20: with `gfxpayload=keep` the kernel gets simpledrm, fb0 at
  1280x800 (fbcon 160x50), or 640x480 with no EDID; `gfxpayload=text` gives
  vgacon (`Console: colour VGA+ 80x25`, no fb0). Today's BIOS boot has no
  framebuffer at all.
- **gfxmode:** `auto`. On EFI it keeps the GOP's current mode (PL1a: 1280x800
  on OVMF), which simpledrm then inherits as today (OQ7).
- **arm64:** no theme, and the block is not written. Its menu reaches the
  serial line only through the firmware's mirroring of the EFI text console
  (make-img.sh:373-377, boot-menu.md OQ2); gfxterm draws pixels and would take
  the menu off the serial line. arm64 keeps today's menu (OQ13).

## Console font

RT13's launcher already does this (branch `bko-rescue`): at each start on a
VT on a framebuffer it picks the tallest Uni2-Terminus font that leaves 80x24,
from the current font's cell size (`showconsolefont -i`) and the terminal's
size (`stty size`); never on a serial line, and not on VGA text (vgacon).
This spec changes only where it runs: BIOS screen entries now get a VBE
framebuffer, so the pick runs there too, while safe graphics and the serial
entries keep VGA text as today. agetty restarts the launcher, so a resolution
change after a native driver binds is picked up next time.

By that rule: 640x480 gives 16x8 (80x30); 800x600 gives 20x10 (80x30);
1024x768 gives 24x12 (85x32); 1366x768 gives 32x16 (85x24); 1920x1080 gives
32x16 (120x33); 3840x2160 gives 32x16 (240x67), small on a 14-inch 4K panel
(OQ20).

PL7 (2026-12-20) added two things to `pick_font`, as OQ20 recommends:

- **The doubled 32x16 first.** When `setfont -d` on Uni2-Terminus32x16
  (64x32 cells) still leaves 80x24, it is the first pick, with the plain
  pick after it for a kernel or setfont that refuses it; `set_font` loads
  the first that loads. So 3840x2160 gives 120x33 and 2560x1600 80x25,
  doubled; 2560x1440 (160x45) and 1920x1080 (120x33) stay at plain 32x16.
  Proved in QEMU on Chopin (bochs-drm, kernel 7.3, kbd 2.9.0); screendumps in
  `/Users/mchobbit/backotter-work/plymouth-PL7`.
- **Stepping down.** The pick normally only goes taller than the font in
  use. When that font already leaves less than 80x24 (the doubled one picked
  at 2560x1600 or more, the screen since come up at 1920x1080: 60x16), the
  pick goes by the pixels alone, smaller fonts too, so a smaller screen is
  picked up at the launcher's next start as well.

PL8's `console-font` check reads QEMU's screen size from a screendump of the
console and wants the font this rule gives for it, and tty1's cells to be
that screen's in that font.

The kernel's built-in TER16x32 is not used: one size for every screen fails
the 80x24 rule on small ones (OQ14).

## Tests

**boot-test.py.** QEMU already runs with `-display none` and, in some modes,
a QMP socket (`qmp()`, boot-test.py:1120; `-qmp`, :1565). `-display none`
still has a VGA device, so `screendump` works; with `format: png` (QEMU 7.1
and later) it writes PNGs directly.

- A **screen transport** for the splash modes: boot the screen entry by its
  id path (`other>bko-rescue`, `other>bko-rescue-toram`, through the existing
  `bko_entry` patch), and in the same patch set `bko_test_args` to
  `systemd.wants=serial-getty@ttyS0.service`. ttyS0 is then a getty but not a
  kernel console, so `/sys/class/tty/console/active` stays `tty0`, the
  splash stays graphical, and the `SCREEN` rule still holds. That getty runs
  the BackOtter console (stick/layer/etc/systemd/system/
  serial-getty@.service.d/60-backotter-console.conf), so the harness drives
  its menu to the shell item, as it does today (on `bko-rescue`: its `MENU`
  and `TO_MENU`); the boot's run, if any, starts on tty1, the primary
  console. From there `checks.sh` runs unchanged. Meanwhile the harness takes
  a `screendump` every second. No typing on tty2, no keymap or timing
  dependence.
- New checks there:
  - `grub-theme`: a screendump while GRUB waits shows a design of GRUB's
    (UEFI, UEFI+SB and BIOS). boot-test.py has a list of them, `GRUB_DESIGNS`:
    for each, points of its pictures with their colours. It still knows
    the older menu, #1F2937 with the logo at the top, for older images.
    A flat #1F2937 splash matches 22 of the 24 points of Origami's dark
    picture, and only `DESIGN_STEP` (light and dark points must differ) tells
    them apart: check this again if the splash ever gets a large dark panel.
  - `splash-shown`: some screendump between kernel start and tty1's console
    is mostly #1F2937.
  - `splash-esc`: during the splash, QMP `send-key esc`; the next screendump
    is no longer mostly #1F2937 and shows the boot messages (PL10, F5: early
    in the initrd the viewer is empty).
  - `splash-quit`: `plymouth --ping` fails, `plymouth-quit-wait.service`
    ended with result success, and `getty@tty1` started after it (journal
    order, like `key-access-before-console`).
  - `toram-progress`: `/run/backotter-toram-progress` rises and ends at 100.
  - `console-font`: `showconsolefont -C /dev/tty1 -i` gives the size the rule
    gives for QEMU's resolution.
  - `splash-shutdown`: the harness's power-off ends with QEMU gone within
    90 s, and a screendump during it is mostly #1F2937.
  - The screendumps are kept as PNGs in the run dir for the user to look at.
- The existing serial modes gain `serial-plain`: `/proc/cmdline` has no
  `splash`, `plymouth-start.service` was skipped by its condition, and the
  serial stream still matches `KERNEL_START`, `MENU`, `LOGIN` and
  `COUNTDOWN` as today (the regexes themselves do not change).
- `grub-serial` (boot-test.py:850-856) stays as it is: with gfxterm the three
  top titles must still reach the serial line. It passes on GRUB's own COM1
  terminal, so it cannot see OQ16's loss; `uefi-com2-menu` below does.
- In QEMU the initrd's bochs driver takes over from simpledrm during the
  splash, so the DRM hand-over is tested too.

**As built (PL8, 2026-12-20).** `boot-test.py IMG MODE --screen {splash,safe}
[--esc] [--test-args WORDS]`, amd64 Linux on one USB stick only. `splash`
boots `other>bko-rescue` (with `--toram`, `other>bko-rescue-toram`), `safe`
boots `other>bko-rescue-nomodeset`. Where it differs from the plan above:

- The entry is made the default through the 64-byte default field
  (`default_patches`), not `bko_entry`. `$bko_test_args` is set by writing
  `set bko_test_args="WORDS"` over the comment line before make-img.sh's
  `export bko_test_args`, padded to that line's length, in each copy of the
  menu, under BIOS and UEFI alike (`test_args_patches`). WORDS is the
  transport's word and then `--test-args`' words, 67 bytes in all; longer
  stops the run. An image from before the plymouth branch has no such line
  and is refused. Patches that fall in one sector are written together
  (`sector_runs`).
- A screendump comes every second from QEMU's start to the console's menu on
  the serial line, and every quarter second through the power-off. Each is
  classed by the theme's colours: `grub` (a design of `GRUB_DESIGNS`, or
  the older menu: 80% or more #1F2937, and the logo's #2563EB in the top
  band), `splash` (80% or more #1F2937), `black`,
  `text` or `other`. `frames.txt` lists them, and every frame whose class
  changes is kept as a PNG, in `boot-MODE.screens/` beside the log.
- Host checks for `splash`: `grub-theme`; `splash-shown` and Esc's timing
  count only splash frames after GRUB's last frame; `splash-esc`, with
  `--esc` (only `uefi-splash` passes it), wants the frame after Esc under
  half #1F2937 with 1% or more of it neither black nor #1F2937 (the boot
  messages, not the empty viewer of the initrd, PL10 F5) and the frame after
  a second Esc the splash again. Until the viewer shows them, the pair is
  tried again a second after the splash is back, for up to 20 s from the
  first Esc, while the second Esc brings the splash back;
  `splash-shutdown`, since a splash boot powers off before its verdicts.
  For `safe`: `safe-no-splash`. The serial boots get `serial-stream` instead
  (amd64): GRUB's countdown and the kernel's first line on the serial line
  before the console.
- The guest's checks are tagged lines in `stick/linux/screen-checks.sh` (an
  `img-inputs.tsv` `linux ... tests` row), typed after checks.sh: `[splash]`
  `splash-boot` (the `SCREEN` words, `plymouth-start.service`'s condition
  met, `/sys/class/tty/console/active` only `tty0`), `splash-quit`,
  `splash-watchdog` and `console-font`; `[splash-toram]` `toram-progress` and
  `shutdown-hold` (below); `[splash-bios]`
  `bios-simpledrm`; `[safe]` `safe-plain`; `[safe-bios]` `safe-vgacon` (VGA+
  and no DRM card). `console-font` takes QEMU's screen size from a
  screendump of the console ("Console font").
- `splash-watchdog` (user, 2026-12-22), on every `splash` boot whose shell is
  reached: the kernel log has the watchdog's three lines, once each
  (`watching plymouthd (pid N)`, `the switch to the real root, seen at`,
  `plymouthd (pid N) has quit`), no `killing it (SIGKILL)`, and no process of
  it is left. A line missing is a FAIL, so a watchdog that never started,
  gave up or died on the way can't pass. checks.sh's `no-splash-watchdog` is
  the opposite, for the serial, plain and safe graphics boots: no line, no
  process; a `splash` boot leaves it out, as `serial-plain`. The emergency
  pass has no shell, so neither.
- `shutdown-hold` (2026-12-22), on the run from RAM's `splash` boot only.
  There `splash-shutdown` failed 10 of 23 runs, with and without the
  watchdog's change: the power-off took about 6 s, black for 2-7 s, and the
  splash was mostly up for one 0.28 s screendump step or less. Most likely cause:
  `reads-from-ram` drops the page cache just before, so plymouthd is read
  again from the squashfs and is the last thing the power-off waits for. The
  same boots by hand, cache warm and the stick left in, powered off in 2.8 s
  with the splash up. So the check starts a unit, `bko-shutdown-hold`, whose
  stop waits for `plymouth-poweroff.service` to be active (15 s at most) and
  then 2 s: the power-off lasts long enough to see a splash that is drawn,
  and one that isn't still fails. A real power-off with a cold cache can
  still be black for some seconds, with only a flash of the splash.
- checks.sh gains `initrd-plymouth` and `plymouth-theme` (amd64, below) and
  `serial-plain` (no `splash`; `plymouth-start.service` inactive, its
  condition not met or the unit not found), which a `splash` boot leaves
  out.

**boot-modes.sh and img-one.sh.** The modes marked *round* below are
boot-modes.sh modes and join `MODES_linux` (img-one.sh:108); the others are
by hand, run in PL10 with boot-test.py directly (boot-modes.sh's header).
A by-hand mode that later gets a checks file of its own gets a `none` row
in img-inputs.tsv, as the low-RAM modes' have (img-inputs.tsv:39-41).
As built (PL8): the five *round* modes are boot-modes.sh's `uefi-splash`
(`--screen splash --esc`), `uefi-secureboot-splash`, `bios-splash`, `uefi-toram-splash`
(`--toram`) and `bios-safe` (`--screen safe`), all in `MODES_linux`. The
by-hand ones are not boot-modes.sh modes: its header says how to run each
with boot-test.py directly, and none has a checks file of its own.

| Mode | Boots | Checks | |
|---|---|---|---|
| `uefi-splash` | `other>bko-rescue` | the new checks, Esc and shutdown included | *round* |
| `uefi-secureboot-splash` | the same, SB on | `grub-theme`, `splash-shown`, `splash-quit`, `splash-watchdog` | *round* |
| `bios-splash` | the same, BIOS | the same, and simpledrm from VBE | *round* |
| `uefi-toram-splash` | `other>bko-rescue-toram` | the same and `toram-progress` | *round* |
| `bios-safe` | `other>bko-rescue-nomodeset`, BIOS | no `splash`, no `quiet` in `/proc/cmdline`, plymouth skipped, vgacon (no simpledrm card) | *round* |
| `uefi-safe` | the same, UEFI | no `splash`, no `quiet`, plymouth skipped | by hand |
| `uefi-splash-slow` | `other>bko-rescue`, the stick throttled (QEMU `throttling.bps-total`) so kernel to console takes over 2 minutes | `failed-units` 0, `splash-quit`, the console up | by hand |
| `uefi-toram-splash-slow` | `other>bko-rescue-toram`, the stick throttled so that the copy takes over 240 s (some 2.5 MB/s for PL10's 831 MiB), boot-test.py with `--timeout 900` (its 300 s is too short) | the bar up to 100% past 240 s of uptime, `toram-progress`, `splash-watchdog` | by hand |
| `uefi-splash-emergency` | `--screen splash --emergency`: `bko_test_args` adds systemd's short form `emergency` after the transport, since `systemd.unit=emergency.target` does not fit the 67 bytes next to it (PL8) | by screendumps alone (user, 2026-12-21): emergency.target's transaction leaves the transport's serial getty out, so no login comes on ttyS0 (PL10), and none is wanted. GRUB's theme, the splash, then by 60 s three frames in a row after the splash's last show systemd's emergency prompt on tty1: a few lines of text at the top of a black screen, not #1F2937 (boot-test.py's `emergency-screen`). QEMU is stopped, not powered off | by hand |
| `uefi-splash-panic` | `bko_test_args` adds a second, bogus `layerfs-path=` (casper takes the last: `parse_cmdline`, scripts/casper:32-69; PL1b) | the panic shell's text screen | by hand |
| `uefi-splash-lowmem` | `other>bko-rescue-toram` in an 896 MiB guest (user, 2026-12-21): boot-test.py's `low_memory_mib` for PL10's image, its 831 MiB copy rounded up to 64 MiB and 64 more, so the copy does not fit (2 GiB holds it and runs to 100%: PL10) | no copy (`/cdrom` is the stick), the splash's display-message "Not enough RAM to copy the stick: running from it; leave it plugged in" (26ca4f1b, PL10 F3), the console's low-RAM line | by hand |
| `uefi-release-top-splash` | a release image's "Back up this PC" (`SCREEN`, toram, `bko.lowmem=auto`, the boot's run), with the transport | the splash, `toram-progress`, then the existing `--backup-ram` checks | by hand |
| `uefi-dryrun-splash` | `other>bko-rescue-dry-run` | `splash-shown`, `splash-quit`, bko-rescue in dry run | by hand |
| `uefi-com2-menu` | OVMF with its terminal on COM2 only, the release image's menu | the menu is absent on COM2 (OQ16's loss, recorded), and present with `bko_menu=text` in boot.env (PL1a saw both, with the variable set in grub.cfg; `load_env` from boot.env is still open) | by hand |

A `--test` image's top two put `console=` on themselves (make-img.sh:476-480;
boot-test.py:162-165), so only `uefi-release-top-splash` boots the entries
users actually boot.

A stuck plymouthd is checked by hand: the initrd's splash watchdog kills it
(240 s of uptime when PL10 ran; since 2026-12-22, 240 s after the switch to
the real root or the RAM copy's last growth) and the console comes up with 0 failed units. A `break=`
shell can't stop it, since `maybe_break` calls `panic`, which quits plymouth
first (PL1b). PL1b used `systemd.debug_shell` and `kill -STOP` of the pid in
`/run/plymouth/pid` at about 17 s: with no guard neither getty came up in
330 s. PL10 stopped it at 10-25 s (before and after plymouth-read-write) and
found PL4's systemd guard could not fire (F1). The check, with the watchdog:
with the daemon stopped (at about 10 s, and once plymouth-read-write is
active) the splash stays up until 240 s after the `the switch to the real
root` line, then the kernel log has `... is still running at N s of uptime,
240 s after the switch to the real root ...: killing it (SIGKILL)`
(`splash-watchdog` checks the healthy boots), getty@tty1 is
active, `systemctl --failed` is empty, and plymouth-start, plymouth-read-write
and plymouth-quit ended ok. It is not a mode: stopping the daemon at the
right moment would need a hook in the image.

**stick/linux/checks.sh.**

- `initrd-plymouth`: the appended cpio (uncompressed, so `grep -a` finds it,
  as `ro-boot-initrd` does, checks.sh:42) holds `themes/bko/bko.plymouth`.
  The files in the slim's zstd part (`two-step.so`, `label-pango.so`,
  `plymouthd`) are not visible to that method; make-img.sh checks them at
  build time ("Make-img.sh's checks").
- `plymouth-theme`: `/usr/share/plymouth/themes/bko/bko.plymouth`,
  `lock.png`, `entry.png` and `bullet.png` in the root fs. As built (PL8,
  amd64 only, like `initrd-plymouth`): `throbber-0001.png` too, each file
  checked on its own and non-empty, and `ModuleName=two-step` in
  bko.plymouth.
- `failed-units` (checks.sh:89) must stay at 0 in every mode: plymouth's units
  on a serial boot are skipped by condition, not failed, and nothing has a
  short timeout.
- `tty1-console`, `key-access-before-console`, `console-item5` and
  `console-item6` stay as they are (or as `bko-rescue` leaves them).

**testvm/test2/tests/test_arm64_image.py.**

- The kernel-word twin rule (:1330-1343) becomes: base = `other>bko-rescue`'s
  words less `SCREEN`; an entry has `SCREEN` exactly when it has no
  `console=` and no `nomodeset` (amd64; arm64 per OQ13). Every entry has
  `$bko_test_args`; the dry-run entry is in the table.
- The literal `terminal_output console serial` (:1358-1360) stays; the test
  gains the gfxterm block on amd64 and its absence on arm64, and the
  `gfxpayload` per entry.
- The theme files are in the ISO tree's `files` map; the fake ISO
  (`fake_inputs`, :1169-1236) needs nothing new, since the theme comes from
  the repo, not the ISO.
- `spec_menu()` (:204-257) follows the new head.

**Also driven by serial, unchanged:** testvm/realworld/stick-backup-qemu.py
and testvm/holttest1d/img-boot.py boot serial entries; PL8 runs their unit
tests to prove it.

**Digests.**

- The Linux **base**: make-img.sh, `stick/layer/**`, the new `stick/grub/**`
  row, and a new slim through its five files (img_inputs.py:413-421): a full
  build, a refresh is refused (img_inputs.py `parent_check`). PL3 alone
  re-keys nothing: slim-base-layer.sh is a `none` row (img-inputs.tsv:70);
  only the new slim's files do.
- The **tests** digest of **all seven platforms**: boot-test.py and
  boot-modes.sh are `all ... tests` rows (img-inputs.tsv:10-11), so PL8
  re-keys every ImgTest2All cell, BSD, illumos and Haiku included, not only
  img:linux. checks.sh and `MODES_linux` add the Linux ones. OQ17.
- `img-digest.sh --lint` must pass with the new rows (`stick/grub/`,
  `stick/art/`).

No stic digest input changes.

**The path to an image** (each on the user's say-so): PL10's `--test` image
and release image on a farm host from `~/backotter-work/plymouth-wt`; the new
slim seeded as a normal `slim-YYYYMMDD` and `slim` repointed on the round's
hosts *before* the merge (harmless for main as it is: without `splash`
plymouth stays inert); then the merge into main; an image round on Bigfoot
(`stick/img-round.sh`), ImgTest2 (img:linux, or ImgTest2All per OQ17),
`img-publish.sh`; then the A100 and the X13 by hand. make-img.sh's checks
stop a round that would pair the new menu with an old slim.

**Real hardware.** BackShot1 pins `advanced>bko-rescue` through boot.env
(testvm/realworld/backshot1/bs1-to-stick:123), and stick-backup runs on the
A100 use the top entries: both become splash boots on x13, a100 and g3, and
BackShot1All's lanes with them. They drive the stick over SSH, so the splash
itself does not matter to them, but the key-access ordering and the splash
guard do. One BackShot1 run, on a testbed the user names, is a gate before
img-publish.

## Rollback

- **Per boot:** "BackOtter menu (safe graphics)", the serial entries, GRUB's
  `e`, or a stick pinned to `other>bko-rescue-nomodeset` by boot.env
  (`bko-holt stick --boot-default`). `bko_menu=text` in boot.env gives the
  plain GRUB menu.
- **Per build:** drop the `SCREEN` words only. Without `splash` plymouth stays
  inert, so no new slim is needed, and make-img.sh's plymouth checks do not
  apply.
- **Per release:** republish the retained `prev-*` set (img-retain.sh) and
  repoint `slim` back. The old slim directory stays until the new images
  PASS.

## Open questions (recommendations first)

- **OQ1. Who makes the logo, and in what form?** Recommendation: a placeholder
  made in the repo now (the word "BackOtter" in a bold sans, as outlines in
  the SVG, with a plain otter mark, SVG in `stick/art/`, PNG committed),
  replaced when the user brings real art. Sizes: the splash watermark 480x120
  RGBA PNG at 1x (GRUB's pictures are apart since 2026-12-27). No
  HiDPI variants, since plymouth has no @2x lookup.
- **OQ2. Which colours?** Recommendation: the GUI branch's palette (#1F2937
  background, #2563EB accent, #F3F4F6 text, #B91C1C for errors), so splash,
  GRUB and the coming GUI look like one product. (Since 2026-12-27 GRUB's
  designs have colours of their own; the splash keeps these.) The TUI keeps Whiptail's
  blue (rescue-tui.md, approved).
- **OQ3. Spinner or progress bar at boot?** Recommendation: the spinner. A
  boot-up bar on a live medium is a 60 s guess. The bar is for the RAM copy
  only, where the numbers are real.
- **OQ4. How does the splash draw text?** Recommendation: accept
  `plymouth-label` (pango) with Ubuntu's fonts, as forced: two-step's own
  package Depends on it, and Ubuntu's hook then copies `label-pango.so` and
  its fonts as is. No label-freetype, no DejaVu, no hook of our own. The cost
  is pango's closure in the squashfs and the initrd (see "Size budget"); if
  it is over budget, the choice comes back to the user (two-step without
  text is not offered: no subtitle, no message line, no in-splash Esc log).
  PL1b: the packages alone fit (4.06 MiB in the squashfs); the overruns come
  from the rebuilt `/boot/initrd.img` and the initrd's compression level, so
  the user's call is on those ("Size budget"), not on pango.
- **OQ5. What does "safe graphics" boot as?** Recommendation: the plain text
  boot: `nomodeset`, no `quiet`, no `splash`, and `gfxpayload=text` on BIOS.
  It is the entry for "something is wrong with the screen", so it should avoid
  the splash too, and it keeps a text boot one visible item away.
- **OQ6. Do a `--test` image's screen entries get the splash?**
  Recommendation: yes (`bko-rescue`, `bko-rescue-toram`, `bko-rescue-dry-run`),
  so the new splash modes test what users get. Every entry whose console is
  the serial line, the `--test` top two included, stays plain.
- **OQ7. Which GRUB resolution?** Recommendation: `gfxmode=auto`. On EFI it
  keeps the GOP's current mode, so simpledrm and the console get what they
  get today; it is not necessarily the panel's native mode. A fixed
  1920x1080 would make Unifont 16 bigger on 4K screens, but stretches or
  letterboxes other panels and changes what simpledrm and the console get.
  PL1a: `auto` gives 1280x800 on OVMF, and on BIOS vbe the EDID mode, else
  640x480. Revisit after the A100 and X13 photos.
- **OQ8. A graphical GRUB on BIOS?** Recommendation: yes, guarded by `insmod
  vbe` and `terminal_output --append gfxterm`, so a BIOS without VBE gets
  today's menu, and with the framebuffer handed only to `SCREEN` entries.
  Without it a BIOS boot has no framebuffer and no splash.
- **OQ9. A splash at shutdown and reboot?** Recommendation: yes, with messages
  shown.
- **OQ10. The RAM copy: a bar or a text line?** Recommendation: the
  system-upgrade bar with the percentage. A bar reads at a glance across the
  room.
- **OQ11. Force simpledrm open?** Recommendation: yes on `SCREEN` entries,
  with `plymouth.use-simpledrm=2`, the form PL1b shows the 0ubuntu10.1 build
  honours (main.c:454-461 reads the value; the bare word gives 1, Ubuntu's
  default already). Without it a PC whose firmware is at 800x600 or 1024x768
  shows nothing for 12 s (PL1b: splash at 22.1 s, against 10.1 s with `=2`).
  The cost: the splash may blink when the native driver binds, which happens
  at native resolutions anyway.
- **OQ12. Show failed units in the console?** Recommendation: yes, one line
  on the launcher's first notes when there are any. A quiet boot must not
  swallow failures.
- **OQ13. arm64?** (Chosen 2026-12-20: option (a), an arm64 slim with
  plymouth, built on Bigfoot.) Recommendation: the same packages (the arm64 slim on
  Bigfoot) and `SCREEN` on its screen entries only if PL1c shows a splash on
  arm64 QEMU. SPCR adds a serial preferred console even without `console=`,
  which forces plymouth to text; `plymouth.ignore-serial-consoles` is the knob
  if so. GRUB stays plain on arm64 until boot-menu.md OQ2 is settled. If PL1c
  can't run, arm64 gets no `SCREEN` words in this round.
- **OQ14. The console font: picked at run time, or `fbcon=font:TER16x32` on
  the kernel line?** Recommendation: at run time, by RT13's 80x24 rule
  (rescue-tui.md, the Fonts rule in "What RT13 built"), as built. The
  kernel line's font is too big below 1280x768.
- **OQ15. Plymouth in the base or the layer?** Recommendation: the base (a new
  slim). The initrd is built only from the base, and the root's client must
  match the initrd's daemon. The theme stays out of slim, so artwork changes
  need only a normal full build.
- **OQ16. Headless boxes that see GRUB only through the firmware's console
  redirection** (a BMC, COM2, a PCI UART) lose the menu once gfxterm replaces
  `console`; a release image's `timeout=-1` then waits at a menu nobody sees.
  Recommendation: accept it, and give such a box a way back: `bko_menu=text`
  in the stick's boot.env keeps today's `terminal_output console serial`.
  boot.env is written by `bko-holt stick --boot-default` (holt/src, not
  changed here), by `grub-editenv`, or as bs1-to-stick writes it; a
  `bko-holt` option for it is a later change. COM1 boxes keep GRUB's own
  serial menu, and a boot.env default still boots by itself. boot-menu.md
  "Headless boxes" documents it (PL9), and `uefi-com2-menu` records it. The
  alternative, no themed menu at all, gives up half of "option 2 + menu".
- **OQ17. The all-platform re-key.** PL8's boot-test.py and boot-modes.sh
  edits re-key the tests digest of all seven platforms, so ImgTest2All
  reruns everywhere. Recommendation: land PL8 after `bko-rescue` is merged
  and take the new images in the same round as RT13's, whose boot-test.py
  change re-keys them all anyway: one re-key for both. If PL8 must land on
  its own, put the transport and the new checks in a Linux-only file with a
  `linux ... tests` row, so only img:linux re-keys (boot-test.py still gains
  the call, which re-keys all once).
- **OQ18. What does Esc show?** Under `quiet loglevel=3` alone, next to
  nothing. Recommendation: `systemd.show_status=true` on `SCREEN` entries, so
  the in-splash log and the details view list every unit as it starts, while
  plymouth holds the console (tty1 stays clean until it quits), and the
  kernel still prints errors (`loglevel=3`). The alternative, `loglevel=3`
  without `quiet`, brings casper's lines back but floods the log with kernel
  text. PL1b: with `show_status=true` the view lists the `[ OK ]` lines and
  kernel errors; without it, only casper's noise and a raw OSC 3008 line;
  without `quiet`, full systemd status ("Failure visibility").
- **OQ19. GPU modules in the initrd.** plymouth's `FRAMEBUFFER=y` adds
  bochs, cirrus, virtio-gpu and vboxvideo to the initrd, so in VMs they load
  and take over from simpledrm earlier than today; `SCREEN` entries also let
  plymouth move to i915 or amdgpu mid-splash. PL1b: it also adds vga16fb,
  appletbdrm, gm12u320, the tiny SPI panels, thinkpad_acpi and nvram.
  Recommendation: keep both, as rescue-ram.md decided for drivers: no
  real-PC GPU driver (i915, amdgpu, nouveau) enters the initrd, the
  VM drivers are what the root loads today anyway, and the QEMU modes then
  test the hand-over. The alternative, `FRAMEBUFFER=n` in a conf file of our
  own (its order against plymouth's conf-hook a *Check*), keeps the initrd
  as today and moves the blink later. ui.md's "safe graphics only" is the
  GUI's rule and is not changed.
- **OQ20. HiDPI console.** At 3840x2160 the rule gives 32x16, 240x67 cells,
  small on a 14-inch panel. Recommendation: let RT13's pick try a doubled
  32x16 first (`setfont -d`, 64x32 cells) when it still leaves 80x24: 3840x2160
  gives 120x33, 2560x1600 gives 80x25, 2560x1440 stays at 32x16. A small
  change to the launcher (PL7).

- **OQ21. Who chooses GRUB's design, and when?** Open. The user wants three
  designs (Golden River, Hello, Origami), with Hello as the default,
  and has not decided whether the user of a stick chooses at backup time or at
  restore time. All three are built, and Hello is the default. All that is ready: every image holds every design, and `$bko_design`
  names the one to show.
- **OQ22. Should the splash get GRUB's look?** Open. The menu is now a warm
  picture and the splash after it a flat blue-grey. The dark picture that GRUB
  shows after Enter softens the change. Hello's goes from a warm light to the
  splash's blue-grey, and Origami's is blue-grey already.

## Order of work (after approval; source changes by High-effort Opus subagents)

| Step | What | Where |
|------|------|-------|
| PL1a | GRUB scratch checks, ISO and make-img only, on a farm host via `pick-host` under `cmp-run.sh --reserve`, QEMU UEFI, UEFI+SB and BIOS: grubx64.efi's memdisk listed (`fonts/unicode.pf2`), gfxterm drawing text under SB; a theme and PNGs from the ISO tree under SB; `export theme` in a submenu; `--append gfxterm` and `--remove console` (failure, no garbage); the text menu and countdown on serial (`grub-serial`, `COUNTDOWN`); BIOS `vbe` giving simpledrm, and `gfxpayload=text` giving vgacon; what `gfxmode=auto` gives on OVMF and BIOS; the 640x480 layout; OVMF on COM2 showing no menu | scratch |
| PL1b | Plymouth scratch checks in a copy of the slim rootfs, same host: `apt-get -s install --no-install-recommends` (every new package, installed sizes, the size estimate); whether the initramfs trigger rebuilds `/boot/initrd.img`, and whether anything reads it; the hook's files (label-pango, which fonts, the logo) and the font family names; two-step with and without lock, entry and bullet (the silent failure); `plymouth.splash=` honoured; `plymouth.use-simpledrm` and `=2` at 800x600 and 1024x768 on the 0ubuntu10.1 build, with the code cited; subtitle and message line; Esc's view with and without `systemd.show_status=true`; `change-mode --system-upgrade` with `system-update --progress`; `du` speed on tmpfs; `log_warning_msg` under `quiet`; whether the text and details fallbacks show "Ubuntu 26.10" from os-release (reported; changing it is a later choice); `serial-getty@` ordering against `plymouth-quit-wait`; a second `layerfs-path=` winning; a stuck plymouthd and the splash guard; the boot-time baseline per mode | scratch |
| PL1c | arm64: the same splash check in arm64 QEMU, and SPCR (needs Bigfoot's arm64 ISO: the user's say-so) | scratch, Bigfoot |
| PL2 | Artwork: placeholder logo and GRUB pieces per OQ1 and OQ2; img-inputs.tsv rows | `stick/art/`, `stick/grub/themes/bko/`, `stick/img-inputs.tsv` |
| PL3 | Slim: the packages (no alternatives step, PL1b); built on Chopin or Cinqcent (the hosts with the shared slim path, amd64; Bigfoot is arm64) under `pick-host --reserve`, outside a live round, into a scratch dir outside `/bkoscratch/imgbuild/server` (`/bkoscratch/imgbuild/plymouth/slim-YYYYMMDD`, with a janitor-rules.tsv row), `slim` not repointed; sizes against the budget; no initramfs-tools in the base manifest, `/boot/initrd.img` and the initrd's compression as the user decides on PL1b's sizes, the overlay's `install initramfs-tools` still working | `stick/slim-base-layer.sh`, `testvm/janitor-rules.tsv` |
| PL4 | The layer: the theme (the spinner PNGs copied at layer build), the splash guard timer, service and script, key-access `Before=plymouth-quit.service` | `stick/layer/**`, `stick/build-backotter-layer.sh` |
| PL5 | The initrd and the words (after `bko-rescue` is in): the theme from the layer squashfs into make-img.sh's cpio, the build-time checks, the RAM-copy progress in the `copy_live_to` patch, and `SCREEN` on the entries | `stick/make-img.sh` |
| PL6 | GRUB, without `SCREEN`: the gfxterm block after `BOOT_ENV_CFG`, `bko_menu` in its `load_env`, `$bko_test_args`, `entry()`'s gfxpayload argument, BIOS `vbe`, theme files in the `files` map | `stick/make-img.sh` |
| PL7 | The launcher (after `bko-rescue` is in): the failed-units line in the first notes, the doubled font (OQ20) | `stick/layer/usr/lib/backotter/console` |
| PL8a | Harness transport (after `bko-rescue` is in): `bko_test_args` in the `bko_entry` patch, screendumps as PNG, QMP `send-key esc` | `stick/boot-test.py` (or a Linux-only file, OQ17) |
| PL8b | Harness checks and modes; the twin rule and head lines in the unit tests | `stick/boot-test.py`, `stick/boot-modes.sh`, `stick/img-one.sh`, `stick/linux/checks.sh`, `testvm/test2/tests/test_arm64_image.py` |
| PL9 | Docs: boot-menu.md's entry table (kernel words, gfxpayload) and "Headless boxes" (OQ16, `bko_menu`), ui.md's GUI hand-off pointer, rescue-tui.md (the failed-units line, the doubled font) | `docs/design` |
| PL10 | A `--test` image and a release image from `~/backotter-work/plymouth-wt` with the PL3 slim: all Linux boot modes, the *round* splash modes and the by-hand ones; screendumps, sizes and boot times to the user | farm |
| PL11 | The user: look and approve; the new slim seeded as `slim-YYYYMMDD` (img-seed) and `slim` repointed on the round's hosts; then the merge into main; the image round on Bigfoot, ImgTest2 (OQ17), one BackShot1 on a testbed the user names, img-publish; the A100 and X13 by hand (look, Esc, the RAM copy, safe graphics, BIOS if the A100 can, a stopwatch from Enter to the console) | the user, Bigfoot, A100, X13 |

PL1a, PL1b and PL2-PL9 are done (2026-12-20, PL9 2026-12-21; status at
the top); PL1c has not run, and PL10 is next. PL6 changes how the menu
looks and gives BIOS screen entries a framebuffer, but adds no `SCREEN` words; PL5 adds them,
and its build-time checks stop an image that would pair them with a slim
or layer lacking two-step or the theme, so no image ships a silent boot.
PL5, PL7 and PL8 waited for `bko-rescue` in main, merged into `plymouth`
(main 6c7aedc1, 2026-12-20). Source changes are made by
High-effort Opus subagents (project rule), and each step gets a High
lines-review. No step touches `holt/src`, the forks or restore output, so no
adversarial review is needed.

## Not chosen

- **A script-plugin theme.** More freedom, but a small language to maintain
  and test; two-step does all this spec needs.
- **Plymouth's `bgrt` theme** (the firmware's logo). It shows the PC maker's
  logo, not BackOtter's, and on QEMU and many PCs there is none. It stays
  the `default.plymouth` alternative, so it is what a broken `bko` theme
  falls back to (PL1b); make-img.sh's checks keep that from shipping.
- **A full-screen background picture in the splash.** It must be cropped or
  stretched for every aspect; a flat colour needs neither. This was the
  reason against one in GRUB too, until the user chose Golden River on
  2026-12-27. GRUB can crop a picture itself, and this one is drawn wider
  than a 21:9 screen, so nothing is stretched and only its edges are cut.
- **Our own GRUB fonts (.pf2).** Rejected under Secure Boot, and no
  `grub-mkfont` on the build host.
- **label-freetype with DejaVu.** two-step's package forces the pango label
  plugin, and Ubuntu's hook copies it whenever it is there (OQ4).
- **A timeout on `plymouth-quit-wait.service`.** It would fail on any boot
  where key-access runs long; the splash watchdog does the job without a
  failed unit.
- **A systemd timer as the splash guard** (PL4's). A stopped plymouthd
  blocks PID 1 itself, so the timer never fired (PL10, F1).
- **Typing on tty2 to reach a shell.** QMP `send-key` depends on timing, the
  keymap and autovt; `systemd.wants=` of the serial getty does not.
- **The kernel's TER16x32 for everyone** (OQ14).
- **Plymouth in the layer only.** It never reaches the initrd (OQ15).
- **Hiding the kernel and GRUB text with no way back.** Against the user's
  rule on hidden options: Esc, the safe-graphics entry, the serial entries
  and `bko_menu=text` keep it all in reach.

## Out of scope

- The cage GUI and its boot entry (ui.md, branch `bko-rescue-gui`); this spec
  only records the hand-off pattern it should use.
- RT13's launcher itself (rescue-tui.md, built on `bko-rescue`); PL7 adds two
  small things to it.
- A `bko-holt stick` option that writes `bko_menu` (OQ16).
- A Wi-Fi or network status on the splash (the images are wired only).
- Other platforms' loaders and consoles.  FreeBSD's boot screen:
  freebsd-boot-screen.md.
- Real artwork beyond the placeholder (OQ1).
