#!/usr/bin/env bash
# Run on the Mac. Adds Clementi's keys to the farm, the way czerny-trust.sh added Czerny's:
#  - m@clementi into m's authorized_keys on chopin, cinqcent, copland, cage, czerny and clementi itself
#    (and on choubox when it ran, 2026-12-04; choubox left the farm 2026-12-13)
#  - root@clementi into root's authorized_keys on chopin
#  - Clementi's host keys into m's known_hosts on every peer (and root's on chopin)
#  - Clementi's own m authorized_keys gets Czerny's set (the Mac, root@bigfoot, every farm m key),
#    and its known_hosts every peer's host keys, its own and localhost (it was installed fresh)
# Every edited file is backed up as <file>.bak-20261204-clementi first. Idempotent.
# Clementi is reached as root@clementi.local until m's authorized_keys is in place.
set -u
S=bak-20261204-clementi
PEERS="chopin cinqcent copland cage czerny"
SSHO="-o BatchMode=yes -o ConnectTimeout=10"
MKEY=$(ssh $SSHO root@clementi.local cat /home/m/.ssh/id_ed25519.pub) || { echo "no m@clementi key"; exit 1; }
RKEY=$(ssh $SSHO root@clementi.local cat /root/.ssh/id_ed25519.pub) || { echo "no root@clementi key"; exit 1; }
CIP=$(ssh $SSHO root@clementi.local "ip -4 -br a show eno1 | awk '{print \$3}' | cut -d/ -f1")
HK=$(ssh $SSHO root@clementi.local "cat /etc/ssh/ssh_host_ed25519_key.pub /etc/ssh/ssh_host_ecdsa_key.pub" |
     awk -v ip="$CIP" '{print "clementi.local,clementi," ip, $1, $2}')
[ -n "$CIP" ] && [ "$(echo "$HK" | wc -l)" -eq 2 ] || { echo "clementi's address or host keys not found"; exit 1; }

add() { # target(user@host) owner file line...
  local t=$1 u=$2 f=$3; shift 3
  local pre=""; [ "$u" = root ] && case $t in root@*) ;; *) pre="sudo -n";; esac
  printf '%s\n' "$@" | ssh $SSHO $t "
    f=$f; $pre test -e \$f && { $pre test -e \$f.$S || $pre cp -p \$f \$f.$S; }
    while IFS= read -r l; do [ -n \"\$l\" ] || continue; $pre grep -qxF \"\$l\" \$f 2>/dev/null || echo \"\$l\" | $pre tee -a \$f >/dev/null; done
    $pre chmod 600 \$f; [ $u = m ] && $pre chown m:m \$f; true" && echo "ok   $t $u $f" || echo "FAIL $t $u $f"
}

for h in $PEERS; do
  add m@$h.local m /home/m/.ssh/authorized_keys "$MKEY"
  add m@$h.local m /home/m/.ssh/known_hosts "$HK"
done
add m@chopin.local root /root/.ssh/authorized_keys "$RKEY"
add m@chopin.local root /root/.ssh/known_hosts "$HK"

# Clementi's own files: Czerny's m authorized_keys, plus m@clementi (self ssh).
CZAK=$(ssh $SSHO m@czerny.local cat /home/m/.ssh/authorized_keys)
add root@clementi.local m /home/m/.ssh/authorized_keys "$CZAK" "$MKEY"
PHK=""
for h in $PEERS; do
  ip=$(ssh $SSHO m@$h.local "ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p'")
  PHK+=$(ssh $SSHO m@$h.local "cat /etc/ssh/ssh_host_ed25519_key.pub /etc/ssh/ssh_host_ecdsa_key.pub" |
         awk -v n=$h -v ip="$ip" '{print n ".local," n "," ip, $1, $2}')$'\n'
done
GH=$(ssh $SSHO m@czerny.local "grep '^github.com ' /home/m/.ssh/known_hosts")
add root@clementi.local m /home/m/.ssh/known_hosts "$HK" "localhost $(echo "$HK" | head -1 | cut -d' ' -f2-)" "$PHK" "$GH"
add root@clementi.local root /root/.ssh/known_hosts "$HK" "$(echo "$PHK" | grep '^chopin')"

echo; echo "== check: m@clementi -> each host, and each peer -> clementi"
for h in $PEERS clementi; do
  printf '%-9s ' $h; ssh $SSHO m@clementi.local "ssh -o BatchMode=yes -o ConnectTimeout=8 m@$h.local hostname" 2>&1 | tail -1
done
for h in $PEERS; do
  printf '%-9s -> clementi: ' $h; ssh $SSHO m@$h.local 'ssh -o BatchMode=yes -o ConnectTimeout=8 m@clementi.local hostname' 2>&1 | tail -1
done
printf 'root@clementi -> root@chopin: '; ssh $SSHO m@clementi.local 'sudo -n ssh -o BatchMode=yes -o ConnectTimeout=8 root@chopin.local hostname' 2>&1 | tail -1
