# The Pi that types: its three files

They make a Raspberry Pi a plain USB keyboard (US layout, works in the
firmware and GRUB too) that is driven over SSH.  What BackShot1 does with
it: `../README.md`, "The Pi that types".  How to press keys with it:
`docs/usb-keyboards.md`.  There are three Pis, each plugged
into its own testbed, all with the same three files:

| Pi | testbed |
|---|---|
| `x13keyboard.local` | x13 |
| `a100keyboard.local` | a100 |
| `g3keyboard.local` | g3 |

| file | goes to | mode |
|---|---|---|
| `usbkbd` | `/usr/local/bin/usbkbd` | 755 |
| `usbkbd-gadget` | `/usr/local/sbin/usbkbd-gadget` | 755 |
| `usbkbd.service` | `/etc/systemd/system/usbkbd.service` | 644 |

To set one up, as root on the Pi:

1. Give it a host name of its own, then put the three files in place.
2. Add these two lines at the end of `/boot/firmware/config.txt`:

       [all]
       dtoverlay=dwc2,dr_mode=peripheral

3. Run `systemctl enable usbkbd`, then restart the Pi.
4. Plug the Pi's USB data port into the PC.  The PC powers it; it takes about
   30 to 40 s to start.
5. `usbkbd status` prints `configured` when the PC has taken the keyboard.
6. From the controller, `netwatch/install root@NAME.local` adds the network
   watchdog, turns WiFi power saving off and keeps the logs.  What they do:
   `docs/usb-keyboards.md`, "When a Pi drops off the network".

The Pi's USB serial number is its host name, as `hostname` prints it.  The
testbed's conf has the same name in `TYPIST_SERIAL`, and tells the Pis apart by
it.  After a change of host name, restart the Pi.  The controller's user needs
an SSH login as root there without a password, and the Pi's host key in
`~/.ssh/known_hosts`.

`usbkbd` reads text on standard input only, so that a passphrase is in no
process list.  Exit: 0 done, 1 the PC didn't take the keys, 2 a bad request.
