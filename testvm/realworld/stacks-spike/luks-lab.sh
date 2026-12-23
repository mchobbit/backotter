# stacks-spike.py --script: LUKS cases no guest has, on small files in the
# stick's RAM (never the internal disks, which must hash the same as with
# noop.sh).  Each case prints one "lab: ..." line.
#   1. LUKS1 and LUKS2: `cryptsetup open --readonly` and close leave the file
#      byte for byte the same.
#   2. What opens a volume (D5): a LUKS2 volume with a passphrase keyslot and
#      a systemd-tpm2 token on another, then with the passphrase slot killed
#      (TPM-only), then a clevis token, then a systemd-recovery one: luks.sh's
#      luks_kinds (the same reading of --dump-json-metadata, copied here) must
#      call the second and third MACHINE-ONLY.  (luksDump's text can't be
#      read for this: systemd's token plugin prints its own lines in it.)
#   3. A LUKS2 whose secondary header is damaged: does luksDump, or open
#      --readonly, write the repair (libcryptsetup's header auto-recovery)?
#      And with the device read-only below it (a read-only loop device, as
#      `blockdev --setro` on a disk would make it): does it still open?
#   4. luks.sh's guard: a partitioned loop device (as a disk), the damaged
#      LUKS2 in its partition 1, `blockdev --setro` on the whole device only:
#      is the partition read-only too, and do luksDump and open --readonly
#      then leave the bytes as they were?
# shellcheck source=/dev/null
. "$SPIKE_LIB"
LAB=/run/bko-spike/lab
mkdir -p "$LAB"
PW=$LAB/pw
printf 'lab-pass-1' >"$PW"
printf 'lab-pass-2' >"$LAB/pw2"
FMT=(--batch-mode --pbkdf pbkdf2 --pbkdf-force-iterations 1000)
LOOPS=()
SPIKE_CLOSE+=('for l in "${LOOPS[@]}"; do losetup -d "$l" 2>/dev/null; done; rm -rf "$LAB"')
h() { sha256sum <"$1" | cut -d' ' -f1; }
say "tools: $(cryptsetup --version)"

kinds() {   # luks.sh's luks_kinds, LUKS2 part (from the JSON metadata)
    if cryptsetup luksDump --dump-json-metadata "$1" >"$LAB/meta.json" 2>/dev/null && command -v python3 >/dev/null; then
        python3 - "$LAB/meta.json" "$2" <<'EOF'
import json, sys
m = json.load(open(sys.argv[1]))
machine_types = ("systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis")
bound = {}
for t in m.get("tokens", {}).values():
    for k in t.get("keyslots", []):
        bound.setdefault(k, []).append(t.get("type"))
typable = [k for k in m.get("keyslots", {}) if not any(t in machine_types for t in bound.get(k, []))]
print(f"lab: json {sys.argv[2]}: keyslots {sorted(m.get('keyslots', {}))}, tokens {[(t.get('type'), t.get('keyslots')) for t in m.get('tokens', {}).values()]}, typable {typable} -> {'ok' if typable else 'MACHINE-ONLY'}")
EOF
    fi
}

# ---- 1. LUKS1 and LUKS2 open --readonly ---------------------------------------------
step "lab 1: open --readonly on LUKS1 and LUKS2"
for v in luks1 luks2; do
    f=$LAB/$v.img
    truncate -s 40M "$f"
    must cryptsetup luksFormat "${FMT[@]}" --type "$v" --key-file "$PW" "$f"
    a=$(h "$f")
    must cryptsetup open --readonly --key-file "$PW" "$f" "lab-$v"
    dd if="/dev/mapper/lab-$v" of=/dev/null bs=1M count=8 status=none
    must cryptsetup close "lab-$v"
    b=$(h "$f")
    say "lab: $v open --readonly + read + close: $([[ $a == "$b" ]] && echo same || echo CHANGED)"
done

# ---- 2. What opens it ------------------------------------------------------------------
step "lab 2: tokens (D5)"
f=$LAB/tok.img
truncate -s 40M "$f"
must cryptsetup luksFormat "${FMT[@]}" --type luks2 --key-file "$PW" "$f"
must cryptsetup luksAddKey "${FMT[@]}" --key-file "$PW" --new-keyfile "$LAB/pw2" "$f"
printf '%s' '{"type":"systemd-tpm2","keyslots":["1"],"tpm2-blob":"AA==","tpm2-pcrs":[7],"tpm2-pcr-bank":"sha256","tpm2-primary-alg":"ecc","tpm2-policy-hash":"00","tpm2-pin":false}' >"$LAB/tpm2.json"
run cryptsetup token import --json-file "$LAB/tpm2.json" "$f" || say "lab: token import refused (a token plugin checks it?)"
kinds "$f" "passphrase-in-0+tpm2-on-1"
must cryptsetup luksKillSlot --batch-mode "$f" 0
kinds "$f" "tpm2-only"
must cryptsetup luksAddKey "${FMT[@]}" --key-file "$LAB/pw2" --new-keyfile "$PW" --new-key-slot 2 "$f"
printf '%s' '{"type":"clevis","keyslots":["2"],"jwe":{"ciphertext":"","encrypted_key":"","iv":"","protected":"","tag":""}}' >"$LAB/clevis.json"
run cryptsetup token import --json-file "$LAB/clevis.json" "$f" || say "lab: clevis token import refused"
kinds "$f" "tpm2-on-1+clevis-on-2"
must cryptsetup luksAddKey "${FMT[@]}" --key-file "$PW" --new-keyfile "$LAB/pw2" --new-key-slot 3 "$f"
printf '%s' '{"type":"systemd-recovery","keyslots":["3"]}' >"$LAB/rec.json"
run cryptsetup token import --json-file "$LAB/rec.json" "$f" || say "lab: recovery token import refused"
kinds "$f" "tpm2+clevis+systemd-recovery-on-3"

# ---- 3. A damaged secondary header ---------------------------------------------------------
step "lab 3: a damaged secondary LUKS2 header"
for how in luksDump open-ro open-ro-on-ro-loop; do
    f=$LAB/dmg-$how.img
    truncate -s 40M "$f"
    must cryptsetup luksFormat "${FMT[@]}" --type luks2 --key-file "$PW" "$f"
    hs=$(od -An -t u8 --endian=big -j 8 -N 8 "$f" | tr -d ' ')     # hdr_size, the secondary's offset
    # one byte of the secondary's JSON area (past its 4 KiB binary header): its checksum fails
    printf 'X' | dd of="$f" bs=1 seek=$((hs + 4096 + 100)) conv=notrunc status=none
    a=$(h "$f")
    # on a loop device, as on a disk (a file given to cryptsetup itself gets
    # a loop of cryptsetup's own, read-only with --readonly)
    if [[ $how == open-ro-on-ro-loop ]]; then l=$(losetup -r -f --show "$f"); else l=$(losetup -f --show "$f"); fi
    LOOPS+=("$l")
    case $how in
        luksDump) run cryptsetup luksDump "$l" >/dev/null ;;
        open-ro) run cryptsetup open --readonly --key-file "$PW" "$l" lab-dmg && run cryptsetup close lab-dmg ;;
        open-ro-on-ro-loop)
            run cryptsetup open --readonly --key-file "$PW" "$l" lab-dmg && say "lab: opened on a read-only loop" && run cryptsetup close lab-dmg ;;
    esac
    losetup -d "$l"
    b=$(h "$f")
    say "lab: damaged secondary header, $how: $([[ $a == "$b" ]] && echo same || echo "CHANGED (the repair was written)")"
done

# ---- 4. blockdev --setro on the whole disk ------------------------------------------------
step "lab 4: blockdev --setro on the disk guards its partitions"
f=$LAB/disk.img
truncate -s 48M "$f"
printf 'label: gpt\nstart=2048, size=81920\n' | sfdisk -q "$f" || die "sfdisk failed"
l=$(losetup -P -f --show "$f") && LOOPS+=("$l")
udevadm settle
must cryptsetup luksFormat "${FMT[@]}" --type luks2 --key-file "$PW" "${l}p1"
hs=$(od -An -t u8 --endian=big -j 8 -N 8 "${l}p1" | tr -d ' ')
printf 'X' | dd of="${l}p1" bs=1 seek=$((hs + 4096 + 100)) conv=notrunc,fsync status=none
blockdev --flushbufs "$l"
a=$(h "$f")
must blockdev --setro "$l"
say "lab: after --setro on $l: $l ro=$(blockdev --getro "$l"), ${l}p1 ro=$(blockdev --getro "${l}p1")"
run cryptsetup luksDump "${l}p1" >/dev/null
run cryptsetup open --readonly --key-file "$PW" "${l}p1" lab-part && say "lab: opened ${l}p1 under --setro" && run cryptsetup close lab-part
must blockdev --setrw "$l"
blockdev --flushbufs "$l"
b=$(h "$f")
say "lab: damaged secondary header in a partition, disk --setro, luksDump + open --readonly: $([[ $a == "$b" ]] && echo same || echo CHANGED)"
run cryptsetup luksDump "${l}p1" >/dev/null
blockdev --flushbufs "$l"
c=$(h "$f")
say "lab: the same after --setrw, luksDump alone (the control): $([[ $b == "$c" ]] && echo same || echo "CHANGED (the repair was written)")"
losetup -d "$l"
step "done"
