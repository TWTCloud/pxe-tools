/* SPDX-License-Identifier: LGPL-3.0-only */

#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdlib.h>
#include <sys/time.h>
#include <time.h>

/* Loaded only into the audit's disposable Linux processes. Only wall clock
 * readings are fixed. Timers, scheduling and retries still use monotonic time.
 */
static time_t epoch;

__attribute__((constructor))
static void init_clock(void)
{
    const char *value = getenv("PXE_UI_AUDIT_EPOCH");
    char *end;
    if (!value)
        abort();
    epoch = (time_t)strtoll(value, &end, 10);
    if (epoch <= 0 || *end)
        abort();
}

time_t time(time_t *result)
{
    if (result)
        *result = epoch;
    return epoch;
}

int gettimeofday(struct timeval *result, void *zone)
{
    (void)zone;
    result->tv_sec = epoch;
    result->tv_usec = 0;
    return 0;
}

int clock_gettime(clockid_t clock, struct timespec *result)
{
    if (clock == CLOCK_REALTIME || clock == CLOCK_REALTIME_COARSE) {
        result->tv_sec = epoch;
        result->tv_nsec = 0;
        return 0;
    }

    int (*real_clock_gettime)(clockid_t, struct timespec *) = dlsym(RTLD_NEXT, "clock_gettime");
    return real_clock_gettime(clock, result);
}
