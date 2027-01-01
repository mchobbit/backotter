#!/bin/sh
# HT_SOURCE_PREP (ht1.sh), gentoo-sdboot: the entry's `version` line isn't the
# name of the kernel's folder.  Run as root in the guest's throwaway overlay.
# (GBT_ROOT: gbt-test.sh's.)
set -eu
r=${GBT_ROOT:-}
grep -Eqx "ID=(gentoo|\"gentoo\"|'gentoo')" "$r/etc/os-release" || { echo "prep-version: this isn't Gentoo: refused" >&2; exit 1; }
set -- "$r/efi/loader/entries/$(cat "$r/etc/machine-id")"-*.conf
if [ $# != 1 ] || [ ! -f "$1" ]; then echo "prep-version: not one entry of this machine: $*" >&2; exit 1; fi
k=$(sed -n 's/^version[[:space:]]*//p' "$1")
grep -q "^linux.*/$k/linux\$" "$1" || { echo "prep-version: version '$k' isn't the folder's name already" >&2; exit 1; }
sed -i "s/^version.*/version    ${k%%-*} (Gentoo test)/" "$1"
grep -qx "version    ${k%%-*} (Gentoo test)" "$1"
grep -q "^linux.*/$k/linux\$" "$1"
echo "== $1"
cat "$1"
