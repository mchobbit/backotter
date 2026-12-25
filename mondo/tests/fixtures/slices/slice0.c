/* Writes slice 0 of the file named on its command line to stdout, with
 * Mondo's own struct (mondostructures.h) and none of its other code.
 *   cc -D_FILE_OFFSET_BITS=64 -o slice0 slice0.c && ./slice0 /etc/hostname */
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>

struct s_filename_and_lstat_info {
	char filename[512];
	char checksum[64];
	char for_backward_compatibility;
	struct stat properties;
	int use_ntfsprog;
};

int main(int argc, char **argv)
{
	struct s_filename_and_lstat_info s;

	/* Mondo's own is on the stack, with whatever was there. */
	memset(&s, 0xa5, sizeof(s));
	if (argc != 2 || lstat(argv[1], &s.properties))
		return 1;
	strcpy(s.filename, argv[1]);
	strcpy(s.checksum, "00112233445566778899aabbccddeeff");
	s.for_backward_compatibility = '\n';
	s.use_ntfsprog = 0;
	return fwrite(&s, sizeof(s), 1, stdout) != 1;
}
