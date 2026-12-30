#!/bin/sh
# HT_PROBE (ht1.sh): what the Gentoo faults' fixes are about, read in the source
# and in the restored system; it writes nothing.  Tab-separated: path, type,
# mode, uid:gid, size, mtime, link target, sha256, xattrs (NAME=HEX ...); "-"
# where there is none.  Last line: END PROBE.
set -u
r=${GBT_ROOT:-}
t=$(printf '\t')
one() {
    [ -e "$1" ] || [ -L "$1" ] || return 0
    k=other l=- s=- x=-
    if [ -L "$1" ]; then k=symlink l=$(readlink "$1")
    elif [ -d "$1" ]; then k=dir
    elif [ -f "$1" ]; then
        k='file'
        case $1 in *key*) s=not-read ;; *) s=$(sha256sum <"$1"); s=${s%% *} ;; esac
    fi
    if command -v python3 >/dev/null; then
        x=$(python3 -I -c 'import os, sys
p = sys.argv[1]
print(" ".join(n + "=" + os.getxattr(p, n, follow_symlinks=False).hex() for n in sorted(os.listxattr(p, follow_symlinks=False))) or "-")' "$1" 2>/dev/null) || x=unread
    fi
    echo "$1$t$k$t$(stat -c "%a$t%u:%g$t%s$t%.9Y" "$1")$t$l$t$s$t$x"
}
for f in "$r"/boot/initramfs* "$r/etc/kernel" "$r/etc/kernel/entry-token" "$r"/etc/kernel/.bko* "$r"/etc/.bko* "$r"/boot/.bko* \
    "$r"/efi/loader/entries/*.conf "$r"/efi/*/*/initrd "$r"/efi/EFI/Linux/*.efi; do
    one "$f"
done
echo "END PROBE"
