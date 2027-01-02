# The USB keyboards that are driven over WiFi

Each BackShot1 testbed has a Raspberry Pi Zero 2 W plugged into it.  The PC
sees an ordinary USB keyboard.  You log in to the Pi over WiFi and tell it what
to type.  So a session can press keys where SSH can't reach: the firmware, a
boot menu, GRUB, a disk passphrase prompt.

| testbed | its Pi | USB serial number | state on 2027-01-01 |
|---|---|---|---|
| x13 | `root@x13keyboard.local` | `x13keyboard` | works; typed a real passphrase (KaOS) |
| a100 | `root@a100keyboard.local` | `a100keyboard` | works (`usbkbd check`); not tried at a passphrase prompt |
| g3 | `root@g3keyboard.local` | `g3keyboard` | works (`usbkbd check`), since it got another connection, through a hub; not tried at a passphrase prompt |

Use the names, not IP addresses, which can change.  The Pis of a100 and g3
changed names that day, so a label on the dongle may be wrong.

## Before you press a key

The keys go to a real PC, and you can't see its screen.

1. **Is the testbed yours to use?**  Another session may be running a test on
   it: `backshot1 --on x13 claim show`.  A claim of this same controller may
   still be another session's: look for its `bs1-all` or `backshot1` processes
   too.  If you can't tell, ask the user.
2. **Is the Pi on the PC you think?**  While the PC answers SSH, its USB serial
   number must be in this list, read on that PC:

       cat /sys/bus/usb/devices/*/serial

3. **What is on the screen?**  A desktop, a root console or an installer takes
   the keys too.  If it matters, ask the user what the screen shows.

## For a disk passphrase, let BackShot1 do it

BackShot1 makes those checks itself and picks the right passphrase:

- `bs1-all` does it alone, at every typed boot that it can.
- By hand, to restart the installed system and have its passphrase typed:

      BS1_TYPE_KEY=drive backshot1 --on x13 restart

- From the rescue stick, the same in two steps:

      backshot1 --on x13 reboot
      BS1_TYPE_KEY=drive backshot1 --on x13 wait-host

If it can't type, it says `TYPIST=gave-up` and why, and a person types.  How it
decides, and its limits: `testvm/realworld/backshot1/README.md`, "The Pi that
types".

## To press keys yourself

Each Pi has one command, `usbkbd`:

| command | what it does |
|---|---|
| `usbkbd status` | prints `configured` if the PC has accepted the keyboard |
| `usbkbd type` | types the text on its standard input, less one final newline |
| `usbkbd type --enter` | the same, then presses Enter |
| `usbkbd key KEY...` | presses keys, one after the other |
| `usbkbd check` | taps Caps Lock twice, and waits for the PC to answer |

Examples:

    ssh root@x13keyboard.local usbkbd status
    printf '%s' 'hello' | ssh root@x13keyboard.local usbkbd type --enter
    ssh root@x13keyboard.local usbkbd key down down enter
    ssh root@x13keyboard.local usbkbd key ctrl+alt+delete

- **Keys:** a single character, or `enter`, `esc`, `tab`, `space`, `backspace`,
  `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`,
  `left`, `right`, `capslock`, `printscreen`, `scrolllock`, `pause`, `menu`,
  `f1` to `f12`.
- **With a modifier:** `ctrl+`, `shift+`, `alt+`, `super+` or `altgr+` in front,
  as in `ctrl+alt+f2`.
- **Exit code:** 0 done; 1 the PC didn't take the keys, or only some of
  them; 2 a bad request, and nothing was typed.  0 means that the PC took the keys, not that they did what
  you wanted.
- **A secret** goes in from a file, never on the command line, where it would be
  in the shell history and the process list:

      ssh root@x13keyboard.local usbkbd type --enter <FILE

- **Two callers at once** wait for each other, so their keys never mix.

Its limits:

- It types as on a US keyboard, in plain ASCII.  A PC set to another layout shows
  other characters.
- It sends keys only.  It can't read the screen, and it isn't a mouse.
- Switch the PC off before you move any of its USB plugs.  A PC that runs from
  its rescue stick breaks if the stick drops out for a moment (a100 and g3,
  2027-01-01).
- The Pi takes 30 to 40 s to start.  One that is powered by the PC starts when
  the PC gets power, so it can miss a short boot menu after a cold start.
- Anyone with root on a Pi can type on its PC.

## If it doesn't work

| what you see | what to do |
|---|---|
| The Pi's name isn't found | Try again in a minute: it may still be starting.  With the watchdog (below), give it 15 minutes.  Then restart `avahi-daemon` on the Pi, if you can reach it by address. |
| SSH refuses the Pi's key | This controller doesn't know that Pi, or its key changed (a100's and g3's names were swapped on 2027-01-01).  Check with the user, then log in once by hand. |
| SSH asks for a password | This controller's SSH key isn't on the Pi: the user adds it. |
| `not attached` | The PC is off, or the cable isn't in the Pi's port marked USB, or the cable only carries power.  Try another cable, then another port. |
| `not attached`, and the PC's kernel log says `device descriptor read/64, error -71` | Garbled signals: a bad cable or port. |
| `configured`, but nothing happens | `usbkbd check`.  If that passes, the keys arrive, and what is on the screen doesn't use them. |

Please keep the table at the top up to date when you find a change.

## When a Pi drops off the network

Since 2027-01-02 (user) a Pi puts itself right.  Three things are on it:

| what | how |
|---|---|
| **WiFi power saving is off** | so the WiFi chip doesn't sleep |
| **The logs are kept** over a restart | at most 64 MB on the SD card; before, each restart lost them |
| **A network watchdog** runs every minute | see below |

| the Pi | has them |
|---|---|
| x13keyboard | yes, 2027-01-02 |
| g3keyboard | yes, 2027-01-02 |
| a100keyboard | not yet: after the BackShot1All run that uses it |

The network counts as up if the router answers, or if Bigfoot does.  The
router may answer a ping or an ARP request (the question "who has this
address?"), so one that ignores pings is fine.  If neither answers:

- **After 3 minutes** the Pi restarts its WiFi, once.
- **After 10 minutes** the Pi restarts itself.

So a restart of Bigfoot alone changes nothing.  One answer sets the count back
to zero, and so does a restart.  If the router and Bigfoot both stay off, each
Pi restarts about every 11 minutes until one is back.

**It never restarts the Pi while there are keys to press:** while `usbkbd`
types or waits, while a command on the Pi still has a `usbkbd type`, `key` or
`check` in it, and for 3 minutes after the last key.  It then looks again each
minute.  Its limits:

- It sees only what is on the Pi.  It can't know that a controller plans to type.
- A `usbkbd type` whose SSH connection died before its text came still counts.
  It can hold the restart back for about 2 hours, until the Pi drops that
  connection.
- A restart takes the keyboard away from the PC for 30 to 40 s.

To look at it:

    ssh root@x13keyboard.local keyboard-netwatch status
    ssh root@x13keyboard.local journalctl -t keyboard-netwatch
    ssh root@x13keyboard.local journalctl --list-boots

The log has a line when the watch starts, for each minute without an answer, for
each thing it does, and when the network is back.  Nothing else, to spare the card.

To stop it until the Pi's next start, or for good:

    ssh root@x13keyboard.local systemctl stop keyboard-netwatch.timer
    ssh root@x13keyboard.local systemctl disable --now keyboard-netwatch.timer

To install it, or a newer version of it, from the controller (no restart, no
break in the network, no key pressed):

    testvm/realworld/backshot1/typist/netwatch/install root@x13keyboard.local

Its tests: `testvm/test2/tests/test_keyboard_netwatch.py`.  They use stand-in
commands; nobody has yet cut a real Pi's network to watch it work.

## How it is made

The Pi's files, how to install them on another Pi, and what ties a Pi to its
testbed (`TYPIST` and `TYPIST_SERIAL` in `x13.conf`, `a100.conf` and `g3.conf`):
`testvm/realworld/backshot1/typist/README.md`.

A Pi's name must be changed in `/boot/firmware/user-data` as well as with
`hostnamectl`, or cloud-init puts the old one back.  Then restart the Pi: its
USB serial number is its name.
