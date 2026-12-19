/* Run a command and report its own wall time and peak RSS on stderr as
 *   E3STAT <wall_ns> <maxrss_kb> <exit_code>
 * vfork() keeps the harness's memory out of the child's ru_maxrss, which a plain
 * fork+exec from Python would include. */
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    pid_t pid = vfork();
    if (pid == 0) {
        execvp(argv[1], argv + 1);
        _exit(127);
    }
    int status = 0;
    struct rusage ru;
    wait4(pid, &status, 0, &ru);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    long long ns = (long long)(t1.tv_sec - t0.tv_sec) * 1000000000LL + (t1.tv_nsec - t0.tv_nsec);
    int code = WIFEXITED(status) ? WEXITSTATUS(status) : 128;
    fprintf(stderr, "\nE3STAT %lld %ld %d\n", ns, ru.ru_maxrss, code);
    return code;
}
