#!/bin/sh
# HT_SOURCE_PREP (ht1.sh), Gentoo: an /etc/kernel/entry-token that holds the
# machine ID, with a mode and times that bootctl's own file wouldn't have.
# Run as root in the guest's throwaway overlay.  (GBT_ROOT: gbt-test.sh's.)
set -eu
r=${GBT_ROOT:-}
grep -Eqx "ID=(gentoo|\"gentoo\"|'gentoo')" "$r/etc/os-release" || { echo "prep-token: this isn't Gentoo: refused" >&2; exit 1; }
id=$(cat "$r/etc/machine-id")
[ "${#id}" = 32 ] || { echo "prep-token: no machine ID" >&2; exit 1; }
d=$r/etc/kernel t=$r/etc/kernel/entry-token
[ -d "$d" ] || mkdir -m 755 "$d"
printf '%s\n' "$id" >"$t"
chmod 0640 "$t"
touch -d '2020-01-02 03:04:05 UTC' "$t"
touch -d '2020-01-02 04:05:06 UTC' "$d"
[ "$(cat "$t")" = "$id" ]
[ "$(stat -c '%a %Y' "$t") $(stat -c %Y "$d")" = "640 1577934245 1577937906" ]
stat -c '%n: mode %a, owner %u:%g, %s bytes, mtime %y' "$d" "$t"
