# stacks-spike.py --script: the negative control.  Writes 1 MiB of random
# bytes at 1 GiB into the first internal disk (the run's own copy, never the
# guest's image): the result must say "same": false for disk 0, proving the
# hashes see a write.  Run it with --no-save.
dev=/dev/$(lsblk -dnro NAME,TRAN,TYPE | awk '$3 == "disk" && $2 == "nvme" { print $1; exit }')
[[ -b $dev ]] || { echo "no NVMe disk"; exit 1; }
dd if=/dev/urandom of="$dev" bs=1M count=1 seek=1024 conv=fsync status=none && echo "wrote 1 MiB at 1 GiB of $dev"
