#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>

int main(int argc, char **argv) {
    for (int i = 1; i < argc; i++) {
        char *end;
        errno = 0;
        long pid = strtol(argv[i], &end, 10);
        if (errno || end == argv[i] || *end || pid <= 0 || pid > INT_MAX) {
            return 2;
        }

        struct rusage_info_v2 usage = {0};
        if (proc_pid_rusage((int)pid, RUSAGE_INFO_V2, (rusage_info_t *)&usage) == 0) {
            printf("%ld %" PRIu64 "\n", pid, (uint64_t)usage.ri_phys_footprint);
        }
    }

    return 0;
}
