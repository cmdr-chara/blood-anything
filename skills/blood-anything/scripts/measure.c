// Keep Python's pre-exec RSS out of the measured child's high water mark.
#define _DEFAULT_SOURCE
#include <sys/resource.h>
#include <sys/wait.h>
#include <sys/time.h>
#include <stdio.h>
#include <unistd.h>
#include <errno.h>
#include <signal.h>
#include <stdlib.h>
#include <time.h>

static volatile sig_atomic_t child;
static void expire(int sig) {
    (void)sig;
    if (child > 0) kill(child, SIGKILL);
}

int main(int argc, char **argv) {
    if (argc < 4) return 125;
    struct timespec start, end;
    struct rusage usage;
    int status;
    signal(SIGALRM, expire);
    clock_gettime(CLOCK_MONOTONIC, &start);
    child = fork();
    if (child < 0) return 125;
    if (child == 0) {
        execv(argv[3], argv + 3);
        _exit(127);
    }
    alarm((unsigned)strtoul(argv[2], NULL, 10));
    while (wait4(child, &status, 0, &usage) < 0)
        if (errno != EINTR) return 125;
    alarm(0);
    clock_gettime(CLOCK_MONOTONIC, &end);
    if (!WIFEXITED(status)) return 125;
    FILE *f = fopen(argv[1], "w");
    if (!f) return 125;
    fprintf(f, "%lld %lld %lld\n",
            (long long)(end.tv_sec-start.tv_sec)*1000000000 + end.tv_nsec-start.tv_nsec,
            (long long)(usage.ru_utime.tv_sec+usage.ru_stime.tv_sec)*1000000 +
                usage.ru_utime.tv_usec + usage.ru_stime.tv_usec,
            (long long)usage.ru_maxrss);
    if (fclose(f)) return 125;
    return WEXITSTATUS(status);
}
