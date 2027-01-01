#!/bin/sh
# BackOtter's removal (docs/design/distribution.md, "Built (DI2)"): the .deb's
# prerm and the .rpm's preun, the same text in both.  dpkg says "remove", also
# for a purge; rpm says 0.  Anything else is an upgrade, a downgrade or a
# reinstall, and changes nothing.
# Keep it small: an upgrade runs the OLD package's copy, which no new package
# can mend.  No percent sign in it: rpm would expand it.
case $1 in remove | 0) ;; *) exit 0 ;; esac
ours='/usr/libexec/backotter/bko-backup run'
units=/etc/systemd/system
cron=/etc/cron.d/bko-backup
lock=/run/backotter/bko-backup.lock
tarballs=/usr/local/lib/backotter/bko-backup
stopped=''

# left FILE: it doesn't start this package's program.  Only what was seen is said:
# whether backups go on without the package isn't known here.
# DECISION(removal-of-the-tarballs-copy): a package's removal leaves the tarball's copy and its
# timer alone. Alternative: remove that copy too. Default, not asked.
left() {
    [ -e "$1" ] || return 0
    if grep -qsF "$tarballs run" "$1" && [ -x "$tarballs" ]; then
        echo "BackOtter: $1 is left as it is. It names the copy in /usr/local/lib/backotter."
    else
        echo "BackOtter: $1 wasn't written for this package and is left as it is."
        echo "Check that it still works: without this package it may start nothing."
    fi
}

# DECISION(removal-during-a-backup): the package isn't removed while a backup, a check or
# setup is at work; it says so. Alternative: let the backup end without its package, or stop it.
# Default, not asked.
if [ -f "$lock" ] && command -v flock >/dev/null 2>&1; then
    exec 9<"$lock"   # held to the end of this script: no backup starts meanwhile
    if ! flock -n 9; then
        echo "BackOtter isn't removed: a backup, a check or setup is running now." >&2
        echo "Wait until it ends (bko-backup status shows it), then remove the package again." >&2
        echo "To stop a backup that the timer started: systemctl stop bko-backup.service" >&2
        exit 1
    fi
fi

# What setup wrote to start the daily backups, if it starts this package's program.
# The timer's file goes first: cut short after that, the install script says that the backups
# are off.  The service's file goes last: the next removal finds the rest by it.
if grep -qsF "$ours" "$units/bko-backup.service"; then
    rm -f "$units/bko-backup.timer" "$units/timers.target.wants/bko-backup.timer"
    # (It warns that the file is gone, so its words are shown only when it fails.)
    [ ! -d /run/systemd/system ] || said=$(systemctl --quiet stop bko-backup.timer 2>&1) || echo "$said" >&2
    rm -f "$units/bko-backup.service" /var/lib/systemd/timers/stamp-bko-backup.timer
    if [ -d /run/systemd/system ]; then
        systemctl daemon-reload
        systemctl --quiet reset-failed bko-backup.service 2>/dev/null
    fi
    stopped=yes
else
    left "$units/bko-backup.service"
fi
if grep -qsF "$ours" "$cron"; then
    rm -f "$cron"
    stopped=yes
else
    left "$cron"
fi

# What backotter-get wrote so that the system's updates bring BackOtter's: without the key, which
# goes with this package, it would only make them complain.  Known by the key's path: zypper
# writes the file anew without its comment, and the path with one slash after "file:".
for file in /etc/apt/sources.list.d/backotter.sources /etc/zypp/repos.d/backotter.repo /etc/yum.repos.d/backotter.repo; do
    ! grep -qsF /usr/share/backotter/backotter-packages.asc "$file" || rm -f "$file"
done

[ -z "$stopped" ] || echo "BackOtter: this package's daily backups are stopped."
# DECISION(removal-keeps-logs): logs and cache stay, as the settings and the password do, and
# no purge step exists. Alternative: a purge deletes the logs and the cache. Default, not asked.
if [ -e /var/lib/backotter/password ]; then
    echo "BackOtter: your backups are untouched, and these stay on this computer:"
    echo "  /var/lib/backotter    its settings and the password of the backups. This may be"
    echo "                        your only copy: without a password nobody can read them."
    echo "  /var/log/backotter, /var/cache/backotter    logs and a cache"
elif [ -d /var/lib/backotter ]; then   # (a setup that didn't get to its end)
    echo "BackOtter: these stay on this computer:"
    echo "  /var/lib/backotter, /var/log/backotter, /var/cache/backotter"
fi
exit 0
