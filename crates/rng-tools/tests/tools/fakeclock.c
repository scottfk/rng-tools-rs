/*
 * fakeclock.c - a preloaded gettimeofday() that advances by a fixed step per call,
 * so the timing statistics of the C reference and the port come out the same
 *
 * 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
 * 20261208 - Add FAKECLOCK_STEPS, a cycle of steps - Claude - scottfk
 *
 * FAKECLOCK_START: the first call's time, in seconds (default 1700000000).
 * FAKECLOCK_STEP: microseconds added at each later call (default 1234).
 * FAKECLOCK_STEPS: a comma-separated cycle of steps, used instead of FAKECLOCK_STEP.
 * FAKECLOCK_BACK: if n > 0, every n-th call goes back by 2 steps instead, within
 * the same second where it can (to reach elapsed_time()'s wrap-around).
 */
#define _GNU_SOURCE
#include <stdlib.h>
#include <sys/time.h>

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
