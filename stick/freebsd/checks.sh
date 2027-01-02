# Checks boot-test.py runs in the FreeBSD image's root shell, one line at a
# time (keep each check on one line, and every line under 300 characters: the
# serial port's driver, uart(4), holds 384 bytes while the system is busy and
# drops the rest).  Each check prints one line:
# "BKO-CHECK <name> <ok|FAIL> <detail>".  The base system has no Python:
# /tmp/bko-json.lua reads JSON with flua (FreeBSD's own Lua, with libucl);
# config-checks.sh uses it too.  /tmp/bko-ssh.sh USER CMD logs in over SSH
# with the password remote-access set.
#
# FreeBSD's sh edits lines (libedit) on a terminal, echoing despite stty -echo
# and losing the ends of long lines typed faster than it redraws them; the
# first line turns that off, so the terminal reads whole lines itself (and
# the stty -echo boot-test.py typed before then didn't last).
set +o emacs +o vi; stty -echo
cat >/tmp/bko-json.lua <<'EOF'
-- flua bko-json.lua FILE KEY...: print each KEY (a.b.c, or #a.b for a list's length); fails if one is missing
local ucl = require("ucl")
local p = ucl.parser()
assert(p:parse_file(arg[1]))
local doc, out = p:get_object(), {}
for i = 2, #arg do
  local key, count, v = arg[i], false, nil
  if key:sub(1, 1) == "#" then key, count = key:sub(2), true end
  v = doc
  for k in key:gmatch("[^.]+") do v = type(v) == "table" and v[k] or nil end
  assert(v ~= nil, "no " .. arg[i] .. " in " .. arg[1])
  out[#out + 1] = tostring(count and #v or v)
end
print(table.concat(out, " "))
EOF
cat >/tmp/bko-ds.sh <<'EOF'
# The marker's dump_schemas against bko-holt's; none on both sides only for
# an image from before markers named them (holt-json.md, oq11).
f=/.disk/backotter.json
d() { tr -d " \011\012\015" | sed -n 's/.*"dump_schemas":\(\[[0-9,]*]\).*/\1/p'; }
m=$(d <$f); h=$(/usr/local/bin/bko-holt --version --json | d)
echo "marker ${m:-none}, bko-holt ${h:-none}"
test "$m" = "$h" && { test -n "$m" || ! grep -q dump_schemas $f; }
EOF
cat >/tmp/bko-hf.sh <<'EOF'
# The marker's holt_features against bko-holt's api features; a marker with
# none passes: an image from before markers named them (holt-json.md, oq21).
f=/.disk/backotter.json
g() { tr -d " \011\012\015" | sed -n "s/.*\"$1\":\(\[[^]]*]\).*/\1/p"; }
m=$(g holt_features <$f); h=$(/usr/local/bin/bko-holt --version --json | g features)
echo "marker ${m:-none}, bko-holt ${h:-none}"
{ test "$m" = "$h" && test -n "$m"; } || { test -z "$m" && ! grep -q holt_features $f; }
EOF
cat >/tmp/bko-rp.sh <<'EOF'
# bko-rescue's profile on this serial console (rescue-tui.md, RT9): a serial
# console's rule, drawing ASCII; every image has one, so none fails.
b=/usr/local/bin/bko-rescue
test -x $b || { echo "no bko-rescue on this image (every image has one)"; exit 1; }
p=$($b --profile) || exit 1
r=$(echo "$p" | sed -n 's/^rule //p'); l=$(echo "$p" | sed -n 's/^lines //p')
echo "rule $r; lines $l"
case $r in *"serial console"*) ;; *) exit 1 ;; esac
case $l in "ascii "*) ;; *) exit 1 ;; esac
EOF
cat >/tmp/bko-ssh.sh <<'EOF'
pw=$(awk '/^Password: / { print $2 }' /var/run/backotter/remote-access)
printf '#!/bin/sh\necho %s\n' "$pw" >/tmp/bko-askpass
chmod 700 /tmp/bko-askpass
SSH_ASKPASS=/tmp/bko-askpass SSH_ASKPASS_REQUIRE=force ssh -o LogLevel=ERROR \
  -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o NumberOfPasswordPrompts=1 "$1@127.0.0.1" "$2" </dev/null 2>&1
r=$?; rm -f /tmp/bko-askpass; exit $r
EOF
# loader-test.lua, which the image doesn't have: BackOtter's boot screen in a made-up loader, with the image's own files.
base64 -d <<'EOF' | gunzip >/tmp/bko-loader-test.lua
@LOADER_TEST@
EOF
check kernel 'k=$(/usr/libexec/flua /tmp/bko-json.lua /.disk/backotter.json kernel); test "$(uname -r)" = "$k" || { echo "uname -r says $(uname -r), the marker $k"; exit 1; }; echo "$k, as in the marker"'
check hostname 'test "$(hostname)" = backotter && hostname'
check rootfs 'set -- $(mount -p | awk "\$2 == \"/\""); echo "$1 $3 $4"; test "$3" = ufs && case $4 in ro|ro,*) ;; *) exit 1 ;; esac && ! touch /.bko-rw-test 2>/dev/null'
check memory-dirs 'for d in /etc /root /home /var /tmp; do f=$(df "$d" | awk "NR == 2 { print \$1, \$6 }"); case $f in "tmpfs $d") ;; *) echo "$d is on $f"; exit 1 ;; esac; touch $d/.bko && rm $d/.bko || exit 1; done; echo "all tmpfs, writable"'
check installer-gone 'test ! -e /etc/rc.local && test ! -e /usr/freebsd-packages && ! pgrep -q bsdinstall'
check tools 'for c in gpart zpool zfs newfs newfs_msdos fsck_ffs fsck_msdosfs growfs tunefs geli gmirror graid gstripe gconcat mdconfig camcontrol nvmecontrol efibootmgr boot0cfg fstyp ssh sshd; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; echo all present'
# For whoever sits at the console (the user, 2027-01-01): bash with TAB completion, as
# bko-rescue's shell and the menu start it, and the usual small tools.
check user-tools 'for c in "bash --version" "ddrescue --version" "nano --version" "rsync --version" "smartctl --version" "less -V" "ifconfig lo0" "ping -c 1 127.0.0.1"; do $c >/dev/null 2>&1 </dev/null || { echo "$c fails"; exit 1; }; done; echo all run'
check menu-bash 'ENV=/var/run/backotter/shell-env bash --rcfile /usr/local/lib/backotter/bashrc -ic "complete -p -D && alias menu" >/dev/null 2>&1 </dev/null && echo "completion and the menu alias" || { echo "no bash, no completion or no menu alias"; exit 1; }'
check restic-bko '/usr/local/bin/restic-bko version'
check rustic-bko '/usr/local/bin/rustic-bko --version'
check bko-holt '/usr/local/bin/bko-holt --version | grep "^bko-holt [0-9]"'
# bko-rescue (docs/design/rescue-tui.md, RT9): a tool every image carries, as bko-holt
# (the user, 2026-12-14), so an image without it fails; its own checks on this serial
# console: the raw-mode round trip, and a profile of a serial console drawing ASCII.
check bko-rescue 'test -x /usr/local/bin/bko-rescue || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; /usr/local/bin/bko-rescue --version | grep "^bko-rescue [0-9]"'
check rescue-tty 'test -x /usr/local/bin/bko-rescue || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; /usr/local/bin/bko-rescue --check-tty'
check rescue-profile 'sh /tmp/bko-rp.sh'
check dump-schemas 'sh /tmp/bko-ds.sh'
check holt-features 'sh /tmp/bko-hf.sh'
check boot-screen '/usr/libexec/flua /tmp/bko-loader-test.lua /boot/lua /boot/images/backotter >/tmp/bko-lt.out 2>&1; r=$?; grep -v "^ok " /tmp/bko-lt.out; exit $r'
check zfs-no-autoimport 'test "$(sysrc -n zfs_enable)" = NO && ! kldstat -q -n zfs.ko && echo "zfs_enable is NO, zfs.ko not loaded"'
check ro-boot-graid 'v=$(sysctl -n kern.geom.raid.enable) || exit 1; echo "kern.geom.raid.enable: $v"; test "$v" = 0'
check geli-module 'geli load || { echo "geli load failed"; exit 1; }; kldstat -q -m g_eli || { echo "geli load ran, no g_eli module"; exit 1; }; echo "geli load: g_eli loaded"'
check network 'for i in $(seq 30); do a=$(ifconfig -a inet | awk "\$1 == \"inet\" && \$2 !~ /^127\\./ { print \$2 }"); test -n "$a" && break; sleep 1; done; test -n "$a" && echo "$a," $(grep "^nameserver" /etc/resolv.conf)'
check console-screen 'ps -ax -o tt= -o command= | awk "\$1 == \"v0\" && /backotter\\/console/" | grep .'
check console-serial 'ps -ax -o tt= -o command= | awk "\$1 == \"u0\" && /backotter\\/console/" | grep .'
check ttyv1-root-shell 'ps -ax -o tt= -o user= -o comm= | awk "\$1 == \"v1\" && \$2 == \"root\" && \$3 == \"sh\"" | grep .'
check sshd-off-at-boot 'test "$(sysrc -n sshd_enable)" = NO && ! service sshd onestatus >/dev/null 2>&1 && ! ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1'
check remote-access '/usr/local/lib/backotter/remote-access >/tmp/ra.out 2>&1 || { tail -n 3 /tmp/ra.out; exit 1; }; out=$(sh /tmp/bko-ssh.sh backotter whoami); test "$out" = backotter || { echo "$out" | tail -n 3; exit 1; }; echo "password login over SSH works"'
check root-ssh-refused 'out=$(sh /tmp/bko-ssh.sh root "echo logged-in"); case $out in *logged-in*) echo "root logged in"; exit 1 ;; *"Permission denied"*) echo "refused, even with the right password" ;; *) echo "$out"; exit 1 ;; esac'
check marker 'm=$(/usr/libexec/flua /tmp/bko-json.lua /.disk/backotter.json image_id platform base.os base.release zfs.version "#zfs.features") || exit 1; set -- $m; test "$2" = freebsd && test "$6" -gt 0 && echo "$1 $2 $3 $4 zfs $5 $6 features"'
check memory 'echo "$(top -b | sed -n "s/^Mem: //p") of $(( $(sysctl -n hw.physmem) / 1048576 )) MB"'
