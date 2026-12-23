# stacks-spike.py --script: looks, opens nothing.  The disks must hash the same.
lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,SERIAL,MOUNTPOINTS
blkid
echo "key files: $(ls "${SPIKE_KEYS:-/run/spike-keys}" 2>/dev/null | tr '\n' ' ')"
