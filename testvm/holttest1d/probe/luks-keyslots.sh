#!/bin/sh
# HT_PROBE for a LUKS source, with HT_PROBE_KEY=1 (README "Comparison runs"; crypttab-key-link's
# mixed case): every LUKS container's keyslots, and which of them each key the user has
# opens, in the source (logs/probe-src.txt) and in the restored system (logs/probe-dst.txt).
# cmp-keyslots.py compares the two.
#
# It changes no container: isLuks, luksUUID, luksDump, and `open --test-passphrase`, which an
# open and mounted container takes too.  Each key is tried on each active keyslot by itself
# (--key-slot=N), so that a key in two keyslots shows both, and a keyslot no key here opens
# (load's temporary key, left behind) shows as one.  The keys: the guest's passphrase, from
# /run/ht-probe-pass, and the key files crypttab names (its keyfile-offset= and keyfile-size=
# too), /crypto_keyfile.bin, /etc/cryptsetup-keys.d/*.key, and those the initramfs is given:
# cryptsetup-initramfs' KEYFILE_PATTERN, mkinitcpio's FILES, dracut's install_items, and
# rd.luks.key= on the command line.
#
# One record a line, fields split by a tab.  No secret: no key, salt or digest.
#   LUKS  UUID  DEV  VERSION  NAME        NAME: what it is open as, - if it isn't
#   SLOT  UUID  N  KDF AND COST           each active keyslot
#   KEY   UUID  KEY  SLOTS                the keyslots KEY opens (0,1), "none", or "missing":
#                                         KEY names no file here
#   ERR   ...                             something that couldn't be read or tried
# and a last line "END PROBE".  Exit 1 with an ERR line, 3 with no container.
#
# (KEYSLOTS_ROOT: tests only, a directory in place of /.)
export LC_ALL=C PATH="$PATH:/usr/sbin:/sbin"
r=${KEYSLOTS_ROOT:-}
T=$(printf '\t')
w=$(mktemp -d "$r/run/ht-keyslots.XXXXXX") || exit 1
trap 'rm -rf "$w"' EXIT
rec() { (IFS=$T; printf '%s\n' "$*"); }

# The keys: "LABEL <tab> FILE <tab> OFFSET <tab> SIZE", each once.
{
    rec passphrase "$r/run/ht-probe-pass" "" ""
    [ ! -f "$r/etc/crypttab" ] || while read -r n _ k o _; do
        case $n in ""|\#*) continue ;; esac
        case $k in /dev/*|/proc/*|/sys/*|/run/*) continue ;; /*) ;; *) continue ;; esac
        off=$(printf '%s\n' "$o" | tr , '\n' | sed -n 's/^keyfile-offset=//p' | tail -n 1)
        size=$(printf '%s\n' "$o" | tr , '\n' | sed -n 's/^keyfile-size=//p' | tail -n 1)
        rec "$k${off:+ from $off}${size:+ size $size}" "$r$k" "$off" "$size"
    done < "$r/etc/crypttab"
    {
        echo /crypto_keyfile.bin
        echo "/etc/cryptsetup-keys.d/*.key"
        sed -n 's/^[[:space:]]*KEYFILE_PATTERN=//p' "$r/etc/cryptsetup-initramfs/conf-hook"
        sed -n 's/^[[:space:]]*FILES=//p' "$r/etc/mkinitcpio.conf"
        cat "$r"/etc/dracut.conf "$r"/etc/dracut.conf.d/*.conf | sed -n 's/^[[:space:]]*install_items+*=//p'
        tr ' ' '\n' < "$r/proc/cmdline" | sed -n 's/^rd\.luks\.key=//p' | sed 's/^[0-9a-f-]*=//; s/:.*//'
    } 2>/dev/null | tr -d "\"'()" | tr ' ' '\n' | tr : '\n' | while read -r g; do
        case $g in /*) ;; *) continue ;; esac
        for k in "$r"$g; do   # (a pattern, unquoted for that)
            [ -f "$k" ] || continue
            rec "${k#"$r"}" "$k" "" ""
        done
    done
} | awk '!seen[$0]++' > "$w/keys"

# An active keyslot's number and cost, from luksDump on stdin.
slots() {
    awk '
        function put() { if (n != "") print n "\t" kdf (hash != "" ? " " hash : "") cost; n = "" }
        /^Hash spec:/ { spec = $3 }
        /^Key Slot [0-9]+: / { put(); if ($4 == "ENABLED") { n = $3; sub(/:/, "", n); kdf = "pbkdf2"; hash = spec; cost = "" }; next }
        /^[A-Za-z]/ { put(); in2 = /^Keyslots:/; next }
        in2 && /^  [0-9]+: / { put(); n = $1; sub(/:/, "", n); kdf = "?"; hash = cost = ""; if (/unbound/) cost = " unbound"; next }
        n == "" { next }
        $1 == "PBKDF:" { kdf = $2 }
        $1 == "Hash:" { hash = $2 }
        $1 == "Iterations:" { cost = cost " iterations=" $2 }
        $1 == "Time" && $2 == "cost:" { cost = cost " time=" $3 }
        $1 == "Memory:" { cost = cost " memory=" $2 }
        $1 == "Threads:" { cost = cost " threads=" $2 }
        END { put() }'
}

rc=0 any=""
: > "$w/uuids"
for s in "$r"/sys/class/block/*; do
    b=${s##*/}
    case $b in loop*|ram*|zram*|sr*|fd*|"*") continue ;; esac
    d=/dev/$(printf %s "$b" | tr '!' /)
    [ -b "$r$d" ] || [ -n "$r" ] || continue
    cryptsetup isLuks "$r$d" </dev/null 2>/dev/null || continue
    any=1
    if ! u=$(cryptsetup luksUUID "$r$d" </dev/null) || [ -z "$u" ]; then rec ERR "$d" "no UUID"; rc=1; continue; fi
    # (An md member with its metadata at the end shows the array's header.)
    if grep -qxF "$u" "$w/uuids"; then continue; fi
    echo "$u" >> "$w/uuids"
    if ! cryptsetup luksDump "$r$d" </dev/null > "$w/dump"; then rec ERR "$u" "$d" "luksDump failed"; rc=1; continue; fi
    name=-
    for h in "$s"/holders/*/dm/name; do [ ! -f "$h" ] || name=$(cat "$h"); done
    rec LUKS "$u" "$d" "$(awk '/^Version:/ {print $2; exit}' "$w/dump")" "$name"
    slots < "$w/dump" > "$w/slots"
    while IFS=$T read -r n cost; do rec SLOT "$u" "$n" "$cost"; done < "$w/slots"
    while IFS= read -r line; do
        label=$(printf '%s\n' "$line" | cut -f 1) k=$(printf '%s\n' "$line" | cut -f 2)
        off=$(printf '%s\n' "$line" | cut -f 3) size=$(printf '%s\n' "$line" | cut -f 4)
        [ -f "$k" ] || { rec KEY "$u" "$label" missing; continue; }
        opens=""
        while IFS=$T read -r n _; do
            cryptsetup open --test-passphrase --key-slot="$n" --key-file="$k" \
                ${off:+"--keyfile-offset=$off"} ${size:+"--keyfile-size=$size"} "$r$d" </dev/null 2> "$w/err"
            e=$?
            case $e in
                0) opens=$opens${opens:+,}$n ;;
                2) ;;   # (no key of that keyslot)
                *) rec ERR "$u" "$label" "keyslot $n: exit $e: $(head -n 1 "$w/err")"; rc=1 ;;
            esac
        done < "$w/slots"
        rec KEY "$u" "$label" "${opens:-none}"
    done < "$w/keys"
done
[ -n "$any" ] || rc=3
echo "END PROBE"
exit $rc
