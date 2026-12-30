#!/bin/sh
# HT_SOURCE_PREP (ht1.sh), gentoo-ugrd: two extended attributes on the running
# kernel's initramfs, one of them a SELinux label.  Run as root in the guest's
# throwaway overlay.  (GBT_ROOT: gbt-test.sh's.)
set -eu
r=${GBT_ROOT:-}
grep -Eqx "ID=(gentoo|\"gentoo\"|'gentoo')" "$r/etc/os-release" || { echo "prep-xattr: this isn't Gentoo: refused" >&2; exit 1; }
i=$r/boot/initramfs-${GBT_KERNEL:-$(uname -r)}.img
if [ ! -f "$i" ] || [ -L "$i" ]; then echo "prep-xattr: $i isn't a plain file" >&2; exit 1; fi
python3 -I - "$i" <<'PY'
import os, sys
want = {"user.bko-test": b"gbt", "security.selinux": b"system_u:object_r:boot_t:s0\0"}
for name, value in want.items():
    os.setxattr(sys.argv[1], name, value)
for name, value in want.items():
    got = os.getxattr(sys.argv[1], name)
    if got != value:
        sys.exit(f"prep-xattr: {name} is {got!r}, not {value!r}")
    print(sys.argv[1], name, got)
PY
