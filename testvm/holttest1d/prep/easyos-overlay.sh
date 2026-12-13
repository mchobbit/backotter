# HT_SOURCE_PREP for easyos (ht1.sh's default for easyos*): what the running
# overlay writes into EasyOS's session (.session/session1, the upper of /)
# when the user deletes or replaces something of the sfs: a whiteout (a 0:0
# character device) for a file of the sfs removed, and an opaque directory
# (trusted.overlay.opaque "y") for one of its directories removed and made
# again, with a file in it.  Done through /, as EasyOS itself does, under
# documentation and translations only (nothing a boot reads).  What was done
# goes to /root/bko-overlay-marks ("whiteout PATH", "opaque PATH"), which
# ht1.sh's EASYOS_PROBE reads on the source and on the restored boot.  Run
# as root in the guest's throwaway overlay; the session is on the disk
# (.zramtl.flg 0), so nothing needs saving.
set -eu
# (Each search's loop ends in "true": a last test that failed is no error.)
m=/root/bko-overlay-marks
. /etc/rc.d/PUPSTATE
u=/mnt/${WKG_DEV#/dev/}/${WKG_DIR%/}/.session/session1
[ -d "$u" ] || { echo "no session at $u" >&2; exit 1; }
if [ -s $m ]; then cat $m; echo "marks made before: kept"; exit 0; fi
# A path of / that the upper doesn't have: the sfs's alone.
lower_only() { [ ! -e "$u$1" ] && [ ! -L "$u$1" ]; }
roots=""
for r in /usr/share/doc /usr/share/man /usr/share/info /usr/share/locale; do [ -d "$r" ] && roots="$roots $r"; done
[ -n "$roots" ] || { echo "none of /usr/share/doc, man, info, locale" >&2; exit 1; }
# shellcheck disable=SC2086  # (roots: one word each)
f=$(find $roots -mindepth 1 -maxdepth 3 -type f 2>/dev/null | while IFS= read -r x; do lower_only "$x" && { echo "$x"; break; }; done; true)
# shellcheck disable=SC2086
d=$(find $roots -mindepth 1 -maxdepth 2 -type d 2>/dev/null | while IFS= read -r x; do
        case $f in "$x"/*) continue ;; esac
        lower_only "$x" && [ -n "$(ls -A "$x")" ] && { echo "$x"; break; }
    done; true)
if [ -z "$f" ] || [ -z "$d" ]; then echo "no file and directory of the sfs alone under$roots (file \"$f\", directory \"$d\")" >&2; exit 1; fi
rm -f "$f"
rm -rf "$d"
mkdir "$d"
echo "made by HT_SOURCE_PREP easyos-overlay.sh" > "$d/bko-opaque"
sync
printf 'whiteout %s\nopaque %s\n' "$f" "$d" > $m
sync
# The upper has them as overlayfs makes them.
w=$(stat -c %F:%t:%T "$u$f")
[ "$w" = "character special file:0:0" ] || { echo "$u$f isn't a whiteout: $w" >&2; exit 1; }
python3 -c 'import os, sys; v = os.getxattr(sys.argv[1], "trusted.overlay.opaque"); sys.exit(0 if v == b"y" else f"opaque xattr {v!r}")' "$u$d" ||
    { echo "$u$d isn't an opaque directory" >&2; exit 1; }
cat $m
echo "a whiteout and an opaque directory in $u"
