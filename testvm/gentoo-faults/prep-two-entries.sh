#!/bin/sh
# HT_SOURCE_PREP (ht1.sh), gentoo-sdboot: a second systemd-boot entry for the
# same kernel and the same initrd.  Run as root in the guest's throwaway
# overlay.  Its sort-key puts it after the first in systemd-boot's menu, so that
# the first is booted as before: the judge compares the kernel's command line.
# (GBT_ROOT: gbt-test.sh's.)
set -eu
r=${GBT_ROOT:-}
grep -Eqx "ID=(gentoo|\"gentoo\"|'gentoo')" "$r/etc/os-release" || { echo "prep-two-entries: this isn't Gentoo: refused" >&2; exit 1; }
set -- "$r/efi/loader/entries/$(cat "$r/etc/machine-id")"-*.conf
if [ $# != 1 ] || [ ! -f "$1" ]; then echo "prep-two-entries: not one entry of this machine: $*" >&2; exit 1; fi
n=${1%.conf}-again.conf
sed -e 's/^title.*/title      Gentoo Linux (again)/' -e 's/^options.*/& bko.again=1/' -e 's/^sort-key.*/&-again/' "$1" >"$n"
grep -q '^title.*(again)$' "$n"
grep -q '^options.* bko\.again=1$' "$n"
grep -Eq '^sort-key[[:space:]]+[^[:space:]]+-again$' "$n"
[ "$(grep -E '^(linux|initrd)' "$1")" = "$(grep -E '^(linux|initrd)' "$n")" ]
[ "$(grep -Ec '^(linux|initrd)' "$n")" = 2 ]
for f in "$1" "$n"; do echo "== $f"; cat "$f"; done
