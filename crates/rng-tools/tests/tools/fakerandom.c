/*
 * fakerandom.c - a preloaded stand-in for the kernel side of /dev/random as rngd
 * uses it: the RNDADDENTROPY and RNDGETENTCNT ioctls and poll() for POLLOUT, logged
 * and answered as the test asks, on any file
 *
 * 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
 *
 * Active when FAKERANDOM_LOG names the log file. Each call appends a line:
 *   add ent_count=N size=N <hex data> -> result
 *   getentcnt -> result count
 *   poll -> 1
 * FAKERANDOM_ADD: a comma-separated cycle of results for RNDADDENTROPY: "ok", or an
 *   errno number to fail with (default ok).
 * FAKERANDOM_COUNTS: a comma-separated cycle of entropy counts for RNDGETENTCNT, or
 *   "eN" to fail with errno N (default 0).
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <linux/random.h>
#include <poll.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static FILE *fake_log(void)
{
	static FILE *f;
	const char *path = getenv("FAKERANDOM_LOG");
	if (!path)
		return NULL;
	if (!f)
		f = fopen(path, "a");
	return f;
}

/* The n-th entry of a comma-separated cycle, copied into buf. */
static const char *cycle(const char *list, unsigned long n, char *buf, size_t len)
{
	int count = 1;
	for (const char *p = list; *p; p++)
		count += *p == ',';
	n %= count;
	const char *p = list;
	while (n--)
		p = strchr(p, ',') + 1;
	size_t l = strcspn(p, ",");
	if (l >= len)
		l = len - 1;
	memcpy(buf, p, l);
	buf[l] = '\0';
	return buf;
}

int ioctl(int fd, unsigned long req, ...)
{
	static int (*real)(int, unsigned long, ...);
	static unsigned long adds, counts;
	va_list ap;
	va_start(ap, req);
	void *arg = va_arg(ap, void *);
	va_end(ap);
	FILE *f = fake_log();
	char buf[32];
	if (f && req == RNDADDENTROPY) {
		struct rand_pool_info *p = arg;
		const char *r = getenv("FAKERANDOM_ADD");
		r = r ? cycle(r, adds++, buf, sizeof buf) : "ok";
		fprintf(f, "add ent_count=%d size=%d ", p->entropy_count, p->buf_size);
		for (int i = 0; i < p->buf_size; i++)
			fprintf(f, "%02x", ((unsigned char *)p->buf)[i]);
		fprintf(f, " -> %s\n", r);
		fflush(f);
		if (strcmp(r, "ok")) {
			errno = atoi(r);
			return -1;
		}
		return 0;
	}
	if (f && req == RNDGETENTCNT) {
		const char *c = getenv("FAKERANDOM_COUNTS");
		c = c ? cycle(c, counts++, buf, sizeof buf) : "0";
		fprintf(f, "getentcnt -> %s\n", c);
		fflush(f);
		if (c[0] == 'e') {
			errno = atoi(c + 1);
			return -1;
		}
		*(int *)arg = atoi(c);
		return 0;
	}
	if (!real)
		real = (int (*)(int, unsigned long, ...))dlsym(RTLD_NEXT, "ioctl");
	return real(fd, req, arg);
}

int poll(struct pollfd *fds, nfds_t n, int timeout)
{
	static int (*real)(struct pollfd *, nfds_t, int);
	FILE *f = fake_log();
	if (f && n == 1 && fds[0].events == POLLOUT) {
		fprintf(f, "poll timeout=%d -> 1\n", timeout);
		fflush(f);
		fds[0].revents = POLLOUT;
		return 1;
	}
	if (!real)
		real = (int (*)(struct pollfd *, nfds_t, int))dlsym(RTLD_NEXT, "poll");
	return real(fds, n, timeout);
}
