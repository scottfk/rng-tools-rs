/*
 * fakerdrand.c - deterministic stand-ins for the CPUID, RDRAND and RDSEED
 * instructions, for the differential tests of rngd's rdrand source
 *
 * 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
 * 20261208 - Add %K=R and %K!R to the failure lists - Claude - scottfk
 *
 * The tests' build of the C reference calls these in place of the instructions
 * (fakerdrand_stub.S, patched into a copy of rdrand_asm.S, and fake_cpuid() into a
 * copy of rngd_rdrand.c); the port, built with its fake-rdrand feature, finds them
 * in this file preloaded. Everything around the instructions is each side's own.
 *
 * FAKERDRAND_SEED: the generators' seed (default 1).
 * FAKERDRAND_FAILS, FAKERDSEED_FAILS: the calls (counted from 0) that fail, as a
 *   comma-separated list of n or n-m ranges, %K=R (calls with n % K == R) or %K!R
 *   (n % K != R); "all" fails every call.
 * FAKECPUID: comma-separated changes to the real CPUID: rdseed or nordseed (leaf 7
 *   EBX bit 18), nordrand (leaf 1 ECX bit 30), noaes (bit 25), maxleaf=N (leaf 0).
 * FAKERDRAND_LOG: a file each call is appended to ("rdrand 12 ok").
 */
#define _GNU_SOURCE
#include <cpuid.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint64_t splitmix(uint64_t *s)
{
	uint64_t z = (*s += 0x9e3779b97f4a7c15ULL);
	z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ULL;
	z = (z ^ (z >> 27)) * 0x94d049bb133111ebULL;
	return z ^ (z >> 31);
}

static int in_list(const char *list, unsigned long n)
{
	if (!list)
		return 0;
	if (!strcmp(list, "all"))
		return 1;
	while (*list) {
		char *end;
		if (*list == '%') {
			unsigned long k = strtoul(list + 1, &end, 10);
			char op = *end;
			unsigned long r = strtoul(end + 1, &end, 10);
			if (k && (op == '=' ? n % k == r : n % k != r))
				return 1;
			if (*end != ',')
				break;
			list = end + 1;
			continue;
		}
		unsigned long a = strtoul(list, &end, 10), b = a;
		if (*end == '-')
			b = strtoul(end + 1, &end, 10);
		if (n >= a && n <= b)
			return 1;
		if (*end != ',')
			break;
		list = end + 1;
	}
	return 0;
}

static void log_call(const char *what, unsigned long n, int ok)
{
	const char *path = getenv("FAKERDRAND_LOG");
	if (!path)
		return;
	FILE *f = fopen(path, "a");
	if (f) {
		fprintf(f, "%s %lu %s\n", what, n, ok ? "ok" : "fail");
		fclose(f);
	}
}

static int insn(const char *what, const char *fails_env, uint64_t salt, uint64_t *state, int *init,
		unsigned long *calls, uint64_t *out)
{
	if (!*init) {
		const char *s = getenv("FAKERDRAND_SEED");
		*state = (s ? strtoull(s, NULL, 0) : 1) ^ salt;
		*init = 1;
	}
	unsigned long n = (*calls)++;
	int ok = !in_list(getenv(fails_env), n);
	if (ok)
		*out = splitmix(state);
	log_call(what, n, ok);
	return ok;
}

int fake_rdrand64(uint64_t *out)
{
	static uint64_t state;
	static int init;
	static unsigned long calls;
	return insn("rdrand", "FAKERDRAND_FAILS", 0, &state, &init, &calls, out);
}

int fake_rdseed64(uint64_t *out)
{
	static uint64_t state;
	static int init;
	static unsigned long calls;
	return insn("rdseed", "FAKERDSEED_FAILS", 0x5eed5eed5eed5eedULL, &state, &init, &calls, out);
}

static int has(const char *list, const char *word)
{
	size_t n = strlen(word);
	while (list && *list) {
		if (!strncmp(list, word, n) && (list[n] == ',' || list[n] == '\0' || list[n] == '='))
			return 1;
		list = strchr(list, ',');
		if (list)
			list++;
	}
	return 0;
}

/* out: eax, ecx, edx, ebx (rngd_rdrand.c's struct cpuid) */
void fake_cpuid(unsigned int leaf, unsigned int subleaf, uint32_t *out)
{
	unsigned int a, b, c, d;
	__cpuid_count(leaf, subleaf, a, b, c, d);
	const char *mods = getenv("FAKECPUID");
	if (leaf == 0 && has(mods, "maxleaf"))
		a = strtoul(strstr(mods, "maxleaf=") + 8, NULL, 0);
	if (leaf == 1 && has(mods, "nordrand"))
		c &= ~(1u << 30);
	if (leaf == 1 && has(mods, "noaes"))
		c &= ~(1u << 25);
	if (leaf == 7 && has(mods, "rdseed"))
		b |= 1u << 18;
	if (leaf == 7 && has(mods, "nordseed"))
		b &= ~(1u << 18);
	out[0] = a;
	out[1] = c;
	out[2] = d;
	out[3] = b;
}
