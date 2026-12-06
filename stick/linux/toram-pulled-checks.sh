# Typed after boot-test.py --toram has unplugged the stick (QMP device_del of
# its USB drive), once toram-checks.sh passed (docs/design/rescue-ram.md, R3):
# the system goes on from RAM, sshd still logs in (remote-access, which
# checks.sh turned on), and the stick tools say the stick isn't there.
check stick-unplugged 'd=$(cat /run/bko-stick-disk); i=0; while test -n "$d" && test -e "/sys/block/$d" && test $i -lt 30; do sleep 1; i=$((i + 1)); done; echo "${d:-no disk} gone after $i s"; test -n "$d" && test ! -e "/sys/block/$d"'
check reads-from-ram 'sync; echo 3 >/proc/sys/vm/drop_caches; n=$(tar cf - /usr/bin /usr/sbin 2>/dev/null | wc -c); echo "read $((n / 1048576)) MiB of /usr/bin and /usr/sbin, caches dropped"; test "$n" -gt 10000000'
check ssh-after-unplug 'pw=$(sed -n "s/^Password: //p" /run/backotter/remote-access); printf "#!/bin/sh\necho %s\n" "$pw" >/root/.askpass; chmod 700 /root/.askpass; who=$(SSH_ASKPASS=/root/.askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null backotter@127.0.0.1 whoami </dev/null 2>/run/ssh-pulled.err); rm -f /root/.askpass; echo "ssh as ${who:-nobody}"; test "$who" = backotter || { tail -n 3 /run/ssh-pulled.err; exit 1; }'
check no-stick-found 'bash -c ". /usr/local/bin/bko-stick-lib; live_medium" >/dev/null 2>&1; r=$?; o=$(bash -c "LOG=/dev/null RUN=/run/backotter; . /usr/local/bin/bko-stick-lib; find_stick" 2>&1); echo "live_medium exit $r; find_stick: $(echo "$o" | grep -o "STOPPED: [^:]*" | head -n 1)"; test $r = 2 && echo "$o" | grep -q "plug that stick in again"'
check memory-after-unplug 'echo "$(free -m | awk "/Mem:/{print \$3 \" MB used of \" \$2}"); swap $(swapon --show=NAME,USED --noheadings | tr "\n" " ")"'
