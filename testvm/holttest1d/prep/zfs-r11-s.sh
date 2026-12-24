#!/bin/sh
CASE=s
# HT_SOURCE_PREP for debian13-zfs in R11's comparison (cmds-6/zfs-4 sparse
# zvols, r2names-2 property values with a tab or newline, zfs-2 encrypted
# clones; ~/backotter-work/r10-r11-cmp/R11.md, approved 2026-12-23).
# prep/zfs-r11-a.sh, -c.sh and -s.sh are this one body; they differ only in
# line 2, CASE=a|c|s (cmp-r11-test.sh holds them to that).  It is copied as
# one file (/root/ht-source-prep) and run by sh, so it sources nothing.
#
# Round 1 builds, under rpool/r11 (at /r11: rpool's mountpoint is /):
#   zvols     sparse (-s, 2G), sparse16k (-s, 1G, volblocksize 16K), thick
#             (256M, its refreservation local), thinafter (256M, then
#             refreservation=none by hand); sparse also has bko:nl.  No data
#             goes into them: load makes zvols empty, on both sides.
#   props     bko:tab (a TAB b c), bko:nl (first NL second), bko:mix
#             (x TAB y NL z TAB local), bko:trail (v NL), bko:plain; its child
#             props/kid inherits them all and has bko:own (k TAB id).  R11's
#             F1 shape (a first line ending in TAB local) is left out: a known
#             limit of the dump's -H text, not a pass gate.
#   vault     encrypted (aes-256-gcm, passphrase, keylocation
#             file:///etc/zfs/r11-vault.pass, whose bytes are
#             prep/zfs-r11-vault.pass's: HT_GUEST_KEY's file, no newline,
#             since the boot stage holds the restored key file to the given
#             key), vault/data with 1 MiB of random bytes in blob; its key
#             loads at boot (zfs-load-key.service when the system has one it
#             can enable, else a oneshot r11-load-key.service before
#             zfs-mount.service: debian13-zfs's zfs-load-key.service is masked).
#   CASE=c    also vault/data@r11, the clone vault/inroot (inside its
#             encryption root: the control) and the clone out (outside it:
#             its encryptionroot is rpool/r11/vault, not an ancestor; zfs-2's
#             refusal).  Clones only here: a restored clone's origin is a
#             judge.py DIFF on Linux, and case a stays a clean PASS.
#   CASE=s    also a sparse 64G zvol big, on a pool of about 12.5 GiB.
# Each value is read back (zfs get -H -o value, as hex) before round 1 ends
# AGAIN.  Round 2, after the reboot: the vault's key loaded at boot
# (keystatus available, mounted yes, the clones' too) and every zvol has
# its /dev/zvol node; exit 1 otherwise.  It ends with neither REBOOT nor
# AGAIN.  Its place is /var/lib/bko-prep/r11-round, removed at the end.
# Run as root in the guest's throwaway overlay.
set -eu
case $CASE in a|c|s) ;; *) echo "zfs-r11: unknown CASE '$CASE' (a, c or s)" >&2; exit 1 ;; esac
say() { echo "zfs-r11($CASE): $*"; }
die() { echo "zfs-r11($CASE): $*" >&2; exit 1; }
TAB=$(printf '\t')
NL='
'
KEY=bko-r11-vault-pass
KEYFILE=/etc/zfs/r11-vault.pass
P=rpool/r11
ST=/var/lib/bko-prep/r11-round
hex() { printf %s "$1" | od -An -tx1 | tr -d ' \n'; }
# none, as zfs get -p prints it (0) or as it is set.
nores() { case $(zfs get -H -p -o value refreservation "$1") in 0|none) ;; *) return 1 ;; esac; }
# zfs get prints the value and a newline: compare it, as bytes, with $3.
want() {
    got=$(zfs get -H -p -o value "$2" "$1" | od -An -tx1 | tr -d ' \n')
    [ "$got" = "$(hex "$3")0a" ] || die "$1 $2 reads back as hex $got, not $(hex "$3")0a"
}
# want_src DS PROP SOURCE
want_src() {
    got=$(zfs get -H -p -o source "$2" "$1")
    [ "$got" = "$3" ] || die "$1 $2's source is '$got', not '$3'"
}
vols() { zfs list -H -o name -t volume -r "$P"; }
encs() {
    echo "$P/vault $P/vault/data"
    [ "$CASE" != c ] || echo "$P/vault/inroot $P/out"
}

round=$(cat "$ST" 2>/dev/null || echo 1)
command -v zfs >/dev/null || die "no zfs"
zpool list -H -o name rpool >/dev/null || die "no pool rpool"

if [ "$round" = 1 ]; then
    ! zfs list -H "$P" >/dev/null 2>&1 || die "$P exists already (a prep of before?)"
    zfs create "$P"
    [ "$(zfs get -H -o value mountpoint "$P")" = /r11 ] || die "$P isn't at /r11 ($(zfs get -H -o value mountpoint "$P"))"
    # Zvols: sparse ones, a thick one, one made thin by hand.
    zfs create -s -V 2G "$P/sparse"
    zfs create -s -V 1G -o volblocksize=16K "$P/sparse16k"
    zfs create -V 256M "$P/thick"
    zfs create -V 256M "$P/thinafter"
    zfs set refreservation=none "$P/thinafter"
    zfs set "bko:nl=one${NL}two" "$P/sparse"
    for z in sparse sparse16k; do
        nores "$P/$z" || die "$P/$z isn't sparse"
        want_src "$P/$z" refreservation default
    done
    want_src "$P/thick" refreservation local
    [ "$(zfs get -H -p -o value refreservation "$P/thick")" -gt 0 ] || die "$P/thick has no reservation"
    want_src "$P/thinafter" refreservation local
    nores "$P/thinafter" || die "$P/thinafter's refreservation isn't none"
    [ "$CASE" != s ] || zfs create -s -V 64G "$P/big"
    # Property values with a tab or a newline, and a child inheriting them.
    zfs create "$P/props"
    zfs set "bko:tab=a${TAB}b c" "$P/props"
    zfs set "bko:nl=first${NL}second" "$P/props"
    zfs set "bko:mix=x${TAB}y${NL}z${TAB}local" "$P/props"
    zfs set "bko:trail=v${NL}" "$P/props"
    zfs set bko:plain=plain "$P/props"
    zfs create "$P/props/kid"
    zfs set "bko:own=k${TAB}id" "$P/props/kid"
    want "$P/sparse" bko:nl "one${NL}two"
    for ds in props props/kid; do
        want "$P/$ds" bko:tab "a${TAB}b c"
        want "$P/$ds" bko:nl "first${NL}second"
        want "$P/$ds" bko:mix "x${TAB}y${NL}z${TAB}local"
        want "$P/$ds" bko:trail "v${NL}"
        want "$P/$ds" bko:plain plain
    done
    want "$P/props/kid" bko:own "k${TAB}id"
    want_src "$P/props/kid" bko:tab "inherited from $P/props"
    want_src "$P/props/kid" bko:own local
    # The vault: encrypted, its key a file of the system's, loaded at boot.
    (umask 077; printf %s "$KEY" > "$KEYFILE")
    zfs create -o encryption=aes-256-gcm -o keyformat=passphrase \
        -o "keylocation=file://$KEYFILE" "$P/vault"
    zfs create "$P/vault/data"
    head -c 1048576 /dev/urandom > /r11/vault/data/blob
    # The system's own zfs-load-key.service only when it is one systemctl can enable:
    # debian13-zfs has /usr/lib/systemd/system/zfs-load-key.service masked (R11's first
    # run, 2026-12-23: "Failed to enable unit: ... is masked"), and systemctl cat finds a
    # masked unit too.
    zlk=$(systemctl is-enabled zfs-load-key.service 2>/dev/null | head -n 1)
    if [ "$zlk" = enabled ] || [ "$zlk" = disabled ]; then
        systemctl enable zfs-load-key.service
        say "key at boot: zfs-load-key.service"
    else
        cat > /etc/systemd/system/r11-load-key.service <<EOF
[Unit]
Description=R11 comparison: load the key of $P/vault
DefaultDependencies=no
After=zfs-import.target
Before=zfs-mount.service
Requires=zfs-import.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/sbin/zfs load-key $P/vault

[Install]
WantedBy=zfs-mount.service
EOF
        systemctl enable r11-load-key.service
        say "key at boot: r11-load-key.service (zfs-load-key.service: ${zlk:-none})"
    fi
    if [ "$CASE" = c ]; then
        zfs snapshot "$P/vault/data@r11"
        zfs clone "$P/vault/data@r11" "$P/vault/inroot"
        zfs clone "$P/vault/data@r11" "$P/out"
        [ "$(zfs get -H -o value encryptionroot "$P/out")" = "$P/vault" ] || die "$P/out's encryptionroot isn't $P/vault"
        [ "$(zfs get -H -o value origin "$P/out")" = "$P/vault/data@r11" ] || die "$P/out isn't a clone of $P/vault/data@r11"
    fi
    for ds in $(encs); do
        [ "$(zfs get -H -o value encryptionroot "$ds")" = "$P/vault" ] || die "$ds's encryptionroot isn't $P/vault"
    done
    sync
    mkdir -p "${ST%/*}"
    echo 2 > "$ST"
    say "round 1 done: $(zfs list -H -o name -r "$P" | tr '\n' ' ')"
    echo AGAIN
    exit 0
fi

[ "$round" = 2 ] || die "round '$round' in $ST: only 1 and 2"
for ds in $(encs); do
    ks=$(zfs get -H -o value keystatus "$ds")
    mo=$(zfs get -H -o value mounted "$ds")
    if [ "$ks" != available ] || [ "$mo" != yes ]; then
        die "after the reboot $ds has keystatus $ks, mounted $mo: its key didn't load at boot"
    fi
done
[ -s /r11/vault/data/blob ] || die "/r11/vault/data/blob is missing after the reboot"
for z in $(vols); do
    n=0
    while [ ! -e "/dev/zvol/$z" ]; do
        n=$((n + 1)); [ "$n" -le 30 ] || die "no /dev/zvol/$z after the reboot"
        sleep 1
    done
done
rm -f "$ST"; rmdir "${ST%/*}" 2>/dev/null || true
say "round 2 done: vault keyed and mounted at boot, zvols $(vols | tr '\n' ' ')"
