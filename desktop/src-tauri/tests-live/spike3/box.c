// box <pid> [<operation> path|name <value>]: what the sandbox of a running process says: 0 allowed, 1 refused, -1 no answer. With
// the pid alone: 1 when it is in a sandbox.
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int sandbox_check(pid_t pid, const char *operation, int type, ...);
int main(int n, char **a) {
    int r = n < 5 ? sandbox_check(atoi(a[1]), NULL, 0) : sandbox_check(atoi(a[1]), a[2], (strcmp(a[3], "path") ? 2 : 1) | 0x40000000, a[4]);
    printf("%d %d\n", r, r < 0 ? errno : 0);
}
