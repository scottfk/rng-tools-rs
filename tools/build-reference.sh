#!/bin/bash
# build-reference.sh - build upstream C rngd and rngtest as Gentoo builds them, for the differential tests
#
# 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
# 20261208 - Build contrib/randstat too - Claude - scottfk
#
# Usage: tools/build-reference.sh [DIR]
#
# DIR defaults to ../rng-tools (next to this checkout), which is where the tests
# look (override with RNG_TOOLS_REFERENCE=/path). It is a git repository: the
# rng-tools-6.17 release tarball imported unchanged (tag rng-tools-6.17), then a
# commit with the ebuild's src_prepare (tag gentoo-6.17-r1; sys-apps/rng-tools-6.17-r1
# applies no patches, only a sed on a test script). If DIR doesn't exist it is
# made that way from the tarball in DISTDIR.
#
# The build follows the ebuild for hydra's USE flags (none set: no jitterentropy,
# nistbeacon, pkcs11, qrypt, rtlsdr): eautoreconf, econf's paths, and hydra's
# CFLAGS/LDFLAGS. It is built in the source tree (DIR/rngd, DIR/rngtest,
# DIR/contrib/randstat); the
# build products are kept out of git through DIR/.git/info/exclude.

set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
dir=${1:-$here/../rng-tools}
rel=$(cat "$here/tools/REFERENCE_TAG")
pvr=$(sed 's|.*/rng-tools-||' "$here/tools/GENTOO_EBUILD")
distdir=${DISTDIR:-/var/cache/distfiles}
tarball=$distdir/$rel.tar.gz
url=https://github.com/nhorman/rng-tools/archive/v${rel#rng-tools-}.tar.gz
git_id=(-c user.name="rng-tools-rs reference" -c user.email=reference@localhost)

if [[ ! -f $dir/configure.ac ]]; then
	if [[ ! -f $tarball ]]; then
		tarball=$(mktemp -d)/$rel.tar.gz
		curl -fsSL -o "$tarball" "$url"
	fi
	mkdir -p "$dir"
	tar -xzf "$tarball" -C "$dir" --strip-components=1
	cd "$dir"
	git init -q -b main
	git add -A
	git "${git_id[@]}" commit -q -m "Import $rel release tarball unchanged"
	git tag "$rel"
	# The ebuild's src_prepare, before eautoreconf.
	sed -i "s/sleep 30/sleep 120/g" tests/rngtestjitter.sh
	git "${git_id[@]}" commit -q -am "Gentoo $pvr src_prepare: rngtestjitter.sh sleep 30 -> 120"
	git "${git_id[@]}" tag -a "gentoo-$pvr" -m "sys-apps/rng-tools-$pvr sources"
fi
cd "$dir"
if [[ ! -f Makefile ]]; then
	# Build products, so git status stays clean.
	cat > .git/info/exclude <<'EXCL'
*.o
*.a
.deps/
Makefile
Makefile.in
aclocal.m4
autom4te.cache/
compile
config.*
configure
depcomp
install-sh
missing
test-driver
stamp-h1
ar-lib
/rngd
/rngtest
/rngd.8
/rngtest.1
contrib/randstat
tests/*.log
tests/*.trs
EXCL
	autoreconf -fi >/dev/null 2>&1
	CFLAGS="${CFLAGS:--O3 -pipe -march=native}" \
	LDFLAGS="${LDFLAGS:--Wl,-O1 -Wl,--as-needed -Wl,-z,pack-relative-relocs}" \
	./configure -q --prefix=/usr --build=x86_64-pc-linux-gnu --host=x86_64-pc-linux-gnu \
		--mandir=/usr/share/man --infodir=/usr/share/info --datadir=/usr/share \
		--sysconfdir=/etc --localstatedir=/var/lib --datarootdir=/usr/share \
		--disable-dependency-tracking --disable-silent-rules --disable-static \
		--docdir=/usr/share/doc/rng-tools-$pvr --htmldir=/usr/share/doc/rng-tools-$pvr/html \
		--with-sysroot=/ --libdir=/usr/lib64 \
		--disable-jitterentropy --without-nistbeacon --without-pkcs11 --without-rtlsdr --without-qrypt
fi
make -s -j"$(nproc)" rngd rngtest rngd.8 rngtest.1 >/dev/null
make -s -C contrib randstat >/dev/null
echo "reference: $dir/rngd $dir/rngtest $dir/contrib/randstat"
