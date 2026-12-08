/*
 * fakeclock.c - a preloaded gettimeofday() that advances by a fixed step per call,
 * so the timing statistics of the C reference and the port come out the same
 *
 * 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
 * 20261208 - Add FAKECLOCK_STEPS, a cycle of steps - Claude - scottfk
 * 20261208 - Add a monotonic clock_gettime() and alarm() as a read() countdown, for rngd - Claude - scottfk
 *
 * FAKECLOCK_START: the first call's time, in seconds (default 1700000000).
 * FAKECLOCK_STEP: microseconds added at each later call (default 1234).
 * FAKECLOCK_STEPS: a comma-separated cycle of steps, used instead of FAKECLOCK_STEP.
 * FAKECLOCK_BACK: if n > 0, every n-th call goes back by 2 steps instead, within
 * the same second where it can (to reach elapsed_time()'s wrap-around).
 *
 * For rngd's test mode and forced reseeds:
 * FAKECLOCK_MONO_STEP: clock_gettime(CLOCK_MONOTONIC) starts at 1000 s and advances
 *   this many nanoseconds per call (other clocks, and without it, are real).
 * FAKEALARM_READS: alarm(n) with n > 0 doesn't start a timer: SIGALRM is raised
 *   inside the FAKEALARM_READS-th read() call after it, so it lands at the same
 *   point on both sides (alarm(0) cancels). FAKEALARM_LOG names a file each
 *   alarm() call is appended to ("alarm 300").
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static long long now_us = -1;
static long long step = 1234;
static long back;
static unsigned long calls;
static long long steps[64];
static int nsteps, next_step;

static long long env_ll(const char *name, long long def)
{
	const char *s = getenv(name);
	return s && *s ? strtoll(s, NULL, 10) : def;
}

int gettimeofday(struct timeval *restrict tv, void *restrict tz)
{
	(void)tz;
	if (now_us < 0) {
		now_us = env_ll("FAKECLOCK_START", 1700000000) * 1000000LL;
		step = env_ll("FAKECLOCK_STEP", 1234);
		back = (long)env_ll("FAKECLOCK_BACK", 0);
		const char *list = getenv("FAKECLOCK_STEPS");
		while (list && *list && nsteps < 64) {
			char *end;
			steps[nsteps++] = strtoll(list, &end, 10);
			list = *end == ',' ? end + 1 : NULL;
		}
	} else if (nsteps) {
		now_us += steps[next_step];
		next_step = (next_step + 1) % nsteps;
	} else if (back > 0 && ++calls % back == 0) {
		now_us -= 2 * step;
	} else {
		now_us += step;
	}
	tv->tv_sec = now_us / 1000000;
	tv->tv_usec = now_us % 1000000;
	return 0;
}

int clock_gettime(clockid_t clk, struct timespec *ts)
{
	static int (*real)(clockid_t, struct timespec *);
	static long long mono_ns = -1, mono_step;
	if (clk == CLOCK_MONOTONIC && getenv("FAKECLOCK_MONO_STEP")) {
		if (mono_ns < 0) {
			mono_ns = 1000LL * 1000000000LL;
			mono_step = env_ll("FAKECLOCK_MONO_STEP", 0);
		} else {
			mono_ns += mono_step;
		}
		ts->tv_sec = mono_ns / 1000000000LL;
		ts->tv_nsec = mono_ns % 1000000000LL;
		return 0;
	}
	if (!real)
		real = (int (*)(clockid_t, struct timespec *))dlsym(RTLD_NEXT, "clock_gettime");
	return real(clk, ts);
}

static long alarm_reads_left;

unsigned int alarm(unsigned int seconds)
{
	static unsigned int (*real)(unsigned int);
	const char *reads = getenv("FAKEALARM_READS");
	if (reads) {
		const char *log = getenv("FAKEALARM_LOG");
		if (log) {
			char line[32];
			int fd = open(log, O_WRONLY | O_APPEND | O_CREAT, 0644);
			if (fd >= 0) {
				int n = snprintf(line, sizeof line, "alarm %u\n", seconds);
				write(fd, line, n);
				close(fd);
			}
		}
		alarm_reads_left = seconds ? atol(reads) : 0;
		return 0;
	}
	if (!real)
		real = (unsigned int (*)(unsigned int))dlsym(RTLD_NEXT, "alarm");
	return real(seconds);
}

ssize_t read(int fd, void *buf, size_t n)
{
	static ssize_t (*real)(int, void *, size_t);
	if (!real)
		real = (ssize_t (*)(int, void *, size_t))dlsym(RTLD_NEXT, "read");
	ssize_t r = real(fd, buf, n);
	if (alarm_reads_left > 0 && --alarm_reads_left == 0) {
		int e = errno;
		raise(SIGALRM);
		errno = e;
	}
	return r;
}
