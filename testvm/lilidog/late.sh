#!/bin/sh
# /bko-late.sh in the installer's initrd (testvm/make-lilidog.sh), run by
# preseed/late_command with busybox's sh: what the farm adds to the installed
# system in /target.  Its output goes to the installer's syslog.  It says
# BKO-LATE-OK on the serial console at its end; after a failure it shows the
# syslog's last lines there and powers off, as d-i would wait for an answer.
set -e
PASSWORD_HASH='@PASSWORD_HASH@'
finish() {
    rc=$?
    [ "$rc" != 0 ] || { printf '\r\nBKO-LATE-OK\r\n' >/dev/ttyS0; return 0; }
    { tail -n 80 /var/log/syslog; echo "BKO-LATE-FAILED $rc"; } >/dev/ttyS0
    sync
    poweroff -f
}
trap finish EXIT

# openssh-server isn't in the image's pool: from the mirror.
in-target apt-get -o Acquire::Retries=3 update
in-target sh -c 'DEBIAN_FRONTEND=noninteractive apt-get -y -o Acquire::Retries=3 install openssh-server'
in-target systemctl enable ssh.service

mkdir -p /target/root/.ssh
chmod 700 /target/root/.ssh
cp /bko-authorized_keys /target/root/.ssh/authorized_keys
chmod 600 /target/root/.ssh/authorized_keys
in-target usermod -p "$PASSWORD_HASH" root
