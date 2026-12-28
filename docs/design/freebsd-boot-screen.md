# The boot screen of the FreeBSD rescue image

Status: built on branch `feat/freebsd-boot-screen` (user, 2026-12-27: FreeBSD's own boot screen is ugly;
make it pretty, as close as possible to the Linux image's GRUB design "Hello", with a good text version).

FreeBSD's loader shows BackOtter's menu, not its own. FreeBSD's files stay as they are: `/boot/lua/loader.lua`
reads `/boot/lua/local.lua` if there is one, just before the menu, and ours puts BackOtter's menu in the place
of `menu.run`.

| File | What it is |
|------|------------|
| `stick/freebsd/loader/local.lua` | The hook. If anything fails, FreeBSD's menu comes, with its countdown |
| `stick/freebsd/loader/backotter-backup.lua` | Not of the boot screen: the row "Back up this PC to this stick" in FreeBSD's menu, seen only when that comes (`freebsd-stick-backup.md`, "How the menu entry works"; provisional, user to decide) |
| `stick/freebsd/loader/backotter.lua` | The menu, its keys, the text versions |
| `stick/freebsd/loader/backotter-picture.lua` | The version with pictures |
| `stick/freebsd/loader/backotter-places.lua` | Where the pictures stand on each kind of screen (written by the art script) |
| `stick/freebsd/loader/images/` | The pictures, `/boot/images/backotter/` in the image |
| `stick/art/make-freebsd-art.py` | Draws the pictures, with Hello's modules; `freebsd-boot.sha256` has their digests |

## What the user sees

- **UEFI PC:** Hello. The otter, a white card with the rows, a honey bar on the selected one, the key line, and
  the countdown at the top right. After Enter, the same wall in the evening with "Starting BackOtter...", and
  the loader's messages in the lowest fifth of the screen.
- **BIOS PC:** a text screen with a pixel otter. FreeBSD's BIOS loader has no graphics (below).
- **Serial line, and UEFI's own text console:** plain ASCII, 80x24, readable without colour.
- **The kernel's messages** have dark slate (`#1F2937`, the Linux splash's colour) behind them, not black
  (`kern.vt.color.0.rgb` in `loader.conf`). A BIOS PC's text screen stays black.
- **If the kernel can't be loaded:** a plain page and the loader's prompt. The page says whether the kernel's file is missing
  or can't be read, and quotes the loader's last message. `boot` there starts BackOtter, not the maintenance shell; `menu`
  brings the menu back.

First screen: Start BackOtter (Enter, `b`), Other Options... (`o`), Restart (`r`). Other Options: Show more messages
(`v`), Safe mode (`m`, FreeBSD's), Maintenance shell (`s`, single user), Console (`c`), FreeBSD loader prompt
(`p`), Plain text screen (`t`; only where there are pictures), Back (Esc). Every letter works on both screens, the
digits choose a row, Esc on the first screen goes to the loader's prompt, and any key but Enter stops the countdown.

"Plain text screen" is our own text version in the loader's graphical terminal. It helps when the pictures are
slow or garbled: `t` works blind.

## Facts about FreeBSD 15.1's loader

From its sources and from boots in QEMU (2026-12-28).

- **The BIOS loader is text only.** Releases build it with `LOADER_BIOS_TEXTONLY` (on by default,
  `share/mk/src.opts.mk`): no `vbe` command, no `gfx` for Lua, 80x25 in 16 colours. Pictures there need a loader of
  our own, built from FreeBSD's sources with `WITHOUT_LOADER_BIOS_TEXTONLY=yes`; not done.
- That loader reads only the low byte of a key, so **all its arrow keys look alike** (0). In our menu each of them goes to
  the next row, and the key line says so. On a serial line they work.
- That loader's terminal knows few escapes: `ESC[H`, `ESC[y;xH`, `ESC[J`, `ESC[...m` with 0-7, 22-49. A colour after "bold"
  takes the bold away (`ESC[37;1m`, not `1;37`), and a light background blinks.
- **UEFI with the serial line among the firmware's consoles** (`ConOut`) gives the firmware's text console: no pictures,
  16 colours. QEMU's OVMF does this whenever there is a serial port, so a test of the pictures needs `-serial none`.
- Naming a console that the PC doesn't have in `console=` (the test copy names three) puts "console vidconsole is
  unavailable" across the screen; `console=comconsole` without a serial port turns on every console. So the menu
  takes three out of `console`: `vidconsole` under UEFI, `efi` and `eficom` under BIOS, and `comconsole` when it isn't the only
  name and no serial port answered (the loader sets `hw.uart.console` only when one does). It leaves every other name in, known
  to it or not.
- `gfx.fb_putimage(png, x, y, x2, y2, flags)` takes RGBA pictures with 8 bits a channel only, and returns false when it fails.
  It scales bilinearly when `x2`, `y2` say another size; flag 2 leaves the terminal's cells alone. x = 0 means "at the right side".
- **It writes outside its memory** when a picture begins above the terminal's first line, (height - lines x
  letter height) / 2: its copy of the screen begins there, and it doesn't check. `backotter-picture.lua` never draws there.
  Only `gfx.fb_drawrect` may, in one of the terminal's 256 colours; so the wall is white at the top, and the evening dark grey.
- **It knows 8 bits a colour alone.** On a 10-bit screen it draws every picture black and reports no error. So the menu
  shows pictures only when `screen.depth` is 24 or 32, else text. One case can't be told apart: a 10-bit screen whose
  firmware also names the two spare bits of each pixel counts as 32. There `t` (Plain text screen) works blind.
- **A damaged kernel is reported as "can't find 'kernel'"**: the loader tries several places, and each message replaces the one
  before. So the menu looks for the file itself.
- **Keys on a serial line:** a lost `ESC` must not make Down (`ESC [ B`) the letter B, which starts; so `[` alone counts as
  `ESC [`. `CR LF` and `CR NUL` are one Enter. A byte 0 is an arrow key only where there is a BIOS screen.
- The loader has some 64 MB of memory for all this; one picture across a 3840x2160 screen would take 33. So big ones are cut into pieces.
- QEMU's own fault, not the menu's: on a screen of 1366x768 everything is skewed, since QEMU draws 1360 columns.
- Its Lua has whole numbers alone, and no `table`, `math` or `os`.
- After `loader.lua` ends, C code starts the kernel by itself unless `autoboot_delay` is `NO`: the menu sets that
  before it leaves for the prompt.
- The turning bar that shows the loader reading (`twiddle_divisor`) would paint over the pictures; it is off until Enter.
- `efi_max_resolution="1280x800"` in `loader.conf` picks a UEFI screen's size, for tests.

### No splash, no `boot_mute`

FreeBSD can show one still picture while the kernel starts (`boot_mute="YES"`, `splash=...`). We don't use it: it hides
every question that the kernel asks. Tried in QEMU (UEFI, 2026-12-28) with a root that can't be mounted. Without
`boot_mute` the screen shows the kernel's `mountroot>` prompt, which answers `?` with the list of disks. With it, the
screen shows only the logo, for good, `?` and Enter bring nothing, and the serial line is silent too.

## Tests

- `stick/freebsd/loader-test.lua` runs the menu in a made-up loader: 36 sizes of screen with every key, a sweep over some
  5000 more, and every failure above. The image doesn't contain it.
- `testvm/test2/tests/test_freebsd_boot_screen.py`: digests, rows and letters, every picture that a screen needs, the build; and
  `loader-test.lua` with a `lua5.4` command or library, against a stand-in for FreeBSD's `core.lua`. Without either it is
  skipped, and stderr says NOT RUN.
- `boot-test.py --platform freebsd`: `loader-menu` (our menu is on the serial line, and FreeBSD's isn't; the test copy must
  show it there) and `boot-screen`: it types `loader-test.lua` into the booted image and runs it there with the image's own
  `flua`, `/boot/lua` and pictures. So Safe mode, Maintenance shell, Show more messages and Console are tested against
  FreeBSD's own `core.lua`.
- The pictures have no automatic boot test: boot-test's guests have a serial port, so OVMF gives them the text version.
  After a change, look at them: `-serial none`, UEFI, at several sizes.

## Changing the pictures

`stick/art/make-freebsd-art.py` draws all of them again and writes the digests. It needs the modules of the GRUB design Hello;
until those are in `stick/art/` too, `--hello DIR` says where they are. When the rows change, change them in
`backotter.lua` (`M.first`, `M.options`) and in the script (`FIRST`, `OPTIONS`); the tests compare the two.
