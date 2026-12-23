# Run after config-checks.sh when boot-test.py --low-memory boots the "run from
# RAM" serial entry in a guest with less memory than the RAM copy needs
# (docs/design/rescue-ram.md, R3a): casper warns and goes on from the stick,
# whose partition 1 stays /cdrom.
check toram-cmdline 'tr " " "\n" </proc/cmdline | grep -qx toram && echo "toram on the command line"'
check toram-fell-back 's=$(findmnt -nro SOURCE /cdrom); t=$(findmnt -nro FSTYPE /cdrom); echo "/cdrom: $t on ${s:-nothing}; $(free -m | awk "/Mem:/{print \$2}") MB of RAM"; test "$t" = iso9660 && test -b "$s"'
