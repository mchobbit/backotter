#!/bin/sh
# HT_PROBE for R11's comparison on debian13-zfs (prep/zfs-r11-*.sh;
# ~/backotter-work/r10-r11-cmp/R11.md): what ZFS itself says about rpool/r11,
# read without bko-holt's parser, in the source after its dump
# (logs/probe-src.txt) and in the restored system once its verify boot
# settles (logs/probe-dst.txt).  judge.py compares two bko-holt dumps, and a
# value the dump loses is lost on both sides alike; this is the oracle that
# sees it.  `cmp-rig.py r11` judges the two files.
#
# Read-only.  One record a line, fields split by a tab (names and property
# names can hold neither a tab nor a newline):
#   PROP  DS  PROP  SOURCE  HEX   every property `zfs get -s
#         local,received,inherited` lists for a file system or volume under
#         rpool/r11 (inherited too, for props/kid), its value read alone
#         (`zfs get -H -p -o value`, the newline zfs adds included) as hex
#   JSON  ...                     `zfs get -j -p -s local,received all` of
#         the tree on one line, when this zfs has -j (OpenZFS 2.3 on);
#         else "JSON  none" (a second view, information only)
#   ZVOL  DS  PROP  VALUE  SOURCE volsize, volblocksize, refreservation,
#         reservation, volmode of each volume
#   ENC   DS  PROP  VALUE  SOURCE encryption, encryptionroot, keyformat,
#         keylocation, keystatus, mounted, origin of each file system and
#         volume
#   FILE  PATH  SHA256            /r11/vault/data/blob ("missing" if not)
#   POOL  ...                     `zpool list -Hp` (information only)
# and a last line "END PROBE". With no rpool/r11 it says "NONE rpool/r11"
# and exits 3.  The caller records the exit status; it is never a verdict.
export LC_ALL=C
P=rpool/r11
T=$(printf '\t')
if ! zfs list -H -o name "$P" >/dev/null 2>&1; then
    echo "NONE$T$P"; echo "END PROBE"; exit 3
fi
rc=0
zfs get -r -H -p -t filesystem,volume -s local,received,inherited -o name,property,source all "$P" |
    while IFS="$T" read -r ds prop src; do
        h=$(zfs get -H -p -o value "$prop" "$ds" | od -An -tx1 | tr -d ' \n')
        printf 'PROP\t%s\t%s\t%s\t%s\n' "$ds" "$prop" "$src" "$h"
    done || rc=1
if j=$(zfs get -j -p -r -t filesystem,volume -s local,received all "$P" 2>/dev/null); then
    printf 'JSON\t%s\n' "$(printf %s "$j" | tr -d '\n')"
else
    printf 'JSON\tnone\n'
fi
zfs get -r -H -p -t volume -o name,property,value,source \
    volsize,volblocksize,refreservation,reservation,volmode "$P" | sed "s/^/ZVOL$T/" || rc=1
zfs get -r -H -p -t filesystem,volume -o name,property,value,source \
    encryption,encryptionroot,keyformat,keylocation,keystatus,mounted,origin "$P" | sed "s/^/ENC$T/" || rc=1
f=/r11/vault/data/blob
if [ -f "$f" ]; then
    printf 'FILE\t%s\t%s\n' "$f" "$(sha256sum "$f" | cut -d' ' -f1)"
else
    printf 'FILE\t%s\tmissing\n' "$f"
fi
zpool list -Hp | sed "s/^/POOL$T/"
echo "END PROBE"
exit $rc
