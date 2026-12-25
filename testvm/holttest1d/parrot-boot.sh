# parrot-boot.sh: ht1.sh's record of a Parrot OS 7 guest's boot chain
# (parrot7; docs/design/parrot.md, "bko-holt support" and "The parrot7
# guest"), the parts HoltTest must show that the dumps and fsmeta's records
# don't hold, or hold only where the boot stage may change them.  Sent as
# ht1.sh's PARROT_BOOT and run as root on the running guest (sh), with the
# LUKS passphrase on stdin (no final newline; empty when there is none),
# never on a command line.  One line per fact; ht1.sh adds the serial
# console's prompt counts, and judge.py parrot holds the restored disk's
# lines to the source's:
#   luks DEV UUID VERSION        the root's container (/'s mapping's device)
#   slot N ITERATIONS            each enabled LUKS1 key slot, in order
#   opens keyfile|passphrase N   the slot /crypto_keyfile.bin and the
#                                passphrase each open (none: neither)
#   initrd NAME MODE keyfile=yes|no crypttab=yes|no
#                                each /boot/initrd.img-*: its mode, and
#                                whether it holds crypto_keyfile.bin and
#                                etc/crypttab (Calamares's encrypt_hook)
#   bootattr FLAGS               lsattr -d /boot's flags (C and m: NOCOW,
#                                no compression)
#   bootcompression VALUE        /boot's btrfs.compression property (the
#                                xattr): 'TEXT', or unset
#   grubefi cryptomount -u UUID  each such line EFI/Parrot/grubx64.efi
#                                embeds (none: no such line, or no file)
#   esp DIR...                   the ESP's EFI/ directories
umask 077
cat >/run/ht1-parrot-pass
m=$(findmnt -no SOURCE / | sed 's/\[.*//')
d=$(cryptsetup status "$m" 2>/dev/null | sed -n 's/^ *device: *//p')
u=$(cryptsetup luksUUID "$d" 2>/dev/null)
echo "luks ${d:-none} ${u:-none} $(cryptsetup luksDump "$d" 2>/dev/null | sed -n 's/^Version:[[:space:]]*//p')"
cryptsetup luksDump "$d" 2>/dev/null |
    awk '/^Key Slot [0-7]: ENABLED/ { s = $3; sub(/:$/, "", s); next } s != "" && $1 == "Iterations:" { print "slot " s " " $2; s = "" }'
for k in keyfile:/crypto_keyfile.bin passphrase:/run/ht1-parrot-pass; do
    n=${k%%:*} f=${k#*:} s=""
    [ -s "$f" ] && s=$(cryptsetup open --test-passphrase -v --key-file "$f" "$d" 2>&1 | sed -n 's/^Key slot \([0-7]\) unlocked.*/\1/p' | head -n 1)
    echo "opens $n ${s:-none}"
done
rm -f /run/ht1-parrot-pass
for i in /boot/initrd.img-*; do
    [ -f "$i" ] || continue
    l=$(lsinitramfs "$i" 2>/dev/null)
    k=no c=no
    printf '%s\n' "$l" | grep -qx crypto_keyfile.bin && k=yes
    printf '%s\n' "$l" | grep -qx etc/crypttab && c=yes
    echo "initrd ${i#/boot/} $(stat -c %a "$i") keyfile=$k crypttab=$c"
done
echo "bootattr $(lsattr -d /boot 2>/dev/null | cut -d' ' -f1)"
echo "bootcompression $(python3 -I -c 'import errno, os
try:
    print(repr(os.getxattr("/boot", "btrfs.compression").decode(errors="replace")))
except OSError as e:
    print("unset" if e.errno == errno.ENODATA else "error-" + errno.errorcode.get(e.errno, str(e.errno)))' 2>/dev/null || echo unknown)"
g=/boot/efi/EFI/Parrot/grubx64.efi
if [ -f "$g" ] && grep -aqE 'cryptomount -u [0-9a-fA-F-]+' "$g"; then
    grep -aoE 'cryptomount -u [0-9a-fA-F-]+' "$g" | sort -u | sed 's/^/grubefi /'
else
    echo "grubefi none"
fi
echo "esp $(ls -1 /boot/efi/EFI 2>/dev/null | sort | tr '\n' ' ')"
