#!/bin/sh
# HT_SOURCE_PREP (ht1.sh), gentoo-ugrd: the running kernel's initramfs is a
# symlink to a file beside it (named .old, which dump passes over).  Run as
# root in the guest's throwaway overlay.  (GBT_ROOT: gbt-test.sh's.)
set -eu
r=${GBT_ROOT:-}
grep -Eqx "ID=(gentoo|\"gentoo\"|'gentoo')" "$r/etc/os-release" || { echo "prep-link: this isn't Gentoo: refused" >&2; exit 1; }
n=initramfs-${GBT_KERNEL:-$(uname -r)}.img
i=$r/boot/$n
if [ ! -f "$i" ] || [ -L "$i" ]; then echo "prep-link: $i isn't a plain file" >&2; exit 1; fi
[ ! -e "$i.1.old" ] || { echo "prep-link: $i.1.old is there already" >&2; exit 1; }
sum=$(sha256sum <"$i")
mv "$i" "$i.1.old"
ln -s "$n.1.old" "$i"
[ "$(readlink "$i")" = "$n.1.old" ]
[ "$(sha256sum <"$i")" = "$sum" ]
ls -ln "$i" "$i.1.old"
