# Copyright 1999-2026 Gentoo Authors
# Distributed under the terms of the GNU General Public License v2
# 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk

# sys-apps/rng-tools 6.17 with its three programs, rngd, rngtest and randstat,
# replaced by rng-tools-rs's (a strict-compatibility Rust port, built live from
# git).  Everything else is sys-apps/rng-tools-6.17-r1, built and installed as
# that ebuild does it: the man pages, the OpenRC service and its conf.d file,
# and the systemd unit.  rng-tools-rs ports one build, Gentoo's default USE
# flags (see REQUIRED_USE).  The known differences from C are in
# /usr/share/doc/${PF}/rng-tools-rs/QUIRKS.md.
# Keep Gentoo's builds out with a package.mask of sys-apps/rng-tools::gentoo.
# To go back to C, remove that mask, then emerge -1 =sys-apps/rng-tools-6.17-r1,
# or from a binary package made with quickpkg: emerge -1K --getbinpkg=n
# =sys-apps/rng-tools-6.17-r1 (a quickpkg is unsigned: with
# FEATURES=binpkg-request-signature, add FEATURES=-binpkg-request-signature for
# this emerge).

EAPI=8

MY_P="rng-tools-6.17"
# rng-tools-rs's Cargo.lock: update together.
CRATES="libc@0.2.191"
RUST_MIN_VER="1.88.0"

inherit autotools cargo git-r3 systemd

DESCRIPTION="Daemon to use hardware random number generators (rng-tools-rs programs)"
HOMEPAGE="https://github.com/scottfk/rng-tools-rs https://github.com/nhorman/rng-tools"

EGIT_REPO_URI="https://github.com/scottfk/rng-tools-rs.git"
SRC_URI="
	https://github.com/nhorman/rng-tools/archive/v6.17.tar.gz -> ${MY_P}.tar.gz
	${CARGO_CRATE_URIS}
"
S="${WORKDIR}/${MY_P}"
# The rng-tools-rs checkout.
RS="${WORKDIR}/rng-tools-rs"
EGIT_CHECKOUT_DIR="${RS}"

LICENSE="GPL-2 GPL-2+"
# Dependent crate licenses.
LICENSE+=" || ( Apache-2.0 MIT )"
SLOT="0"
IUSE="jitterentropy nistbeacon pkcs11 qrypt rtlsdr selinux"
# rng-tools-rs ports rngd as built with none of the optional sources: hwrng,
# tpm, rdrand and namedpipe only.  selinux only adds a policy.
REQUIRED_USE="!jitterentropy !nistbeacon !pkcs11 !qrypt !rtlsdr"
# The differential tests need the C build and user namespaces.
RESTRICT="test"

DEPEND="
	dev-libs/openssl:=
	sys-libs/libcap
"
RDEPEND="
	${DEPEND}
	selinux? ( sec-policy/selinux-rngd )
"
BDEPEND="virtual/pkgconfig"

pkg_setup() {
	# rng-tools-rs calls glibc's argp and its C23 scanf and strtol.
	use elibc_glibc || die "rng-tools-rs needs glibc"
	# This replaces cargo.eclass's pkg_setup.
	rust_pkg_setup
}

src_unpack() {
	cargo_src_unpack
	git-r3_src_unpack
}

src_prepare() {
	sed -i "s/sleep 30/sleep 120/g" tests/rngtestjitter.sh || die
	default

	eautoreconf
}

src_configure() {
	# C's programs are built as sys-apps/rng-tools-6.17-r1 builds them, for
	# "make install"; rng-tools-rs's replace them.
	local myeconfargs=(
		--disable-jitterentropy
		--without-nistbeacon
		--without-pkcs11
		--without-rtlsdr
		--without-qrypt
	)

	econf "${myeconfargs[@]}"

	pushd "${RS}" >/dev/null || die
	cargo_src_configure
	popd >/dev/null || die
}

src_compile() {
	default

	pushd "${RS}" >/dev/null || die
	cargo_src_compile -p rng-tools --bin rngd --bin rngtest --bin randstat
	popd >/dev/null || die
}

src_install() {
	default

	# rng-tools-rs's programs over C's.
	local f
	for f in sbin/rngd bin/rngtest bin/randstat; do
		[[ -e ${ED}/usr/${f} ]] || die "no C ${f##*/} to replace"
		rm "${ED}/usr/${f}" || die
		exeinto "/usr/${f%/*}"
		doexe "${RS}/$(cargo_target_dir)/${f##*/}"
	done

	newinitd "${FILESDIR}"/rngd-initd-6.11 rngd
	newconfd "${FILESDIR}"/rngd-confd-6.11 rngd
	systemd_dounit rngd.service

	docinto rng-tools-rs
	dodoc "${RS}"/{README,QUIRKS,SECURITY}.md
}

pkg_postinst() {
	elog "rngd, rngtest and randstat are now rng-tools-rs's. Their known"
	elog "differences from C are in ${EROOT}/usr/share/doc/${PF}/rng-tools-rs/QUIRKS.md*."
	elog "To go back, remove any package.mask of sys-apps/rng-tools::gentoo and"
	elog "emerge the C release: emerge -1 =sys-apps/rng-tools-6.17-r1"
	elog "(or emerge -1K --getbinpkg=n =sys-apps/rng-tools-6.17-r1 from a quickpkg,"
	elog "with FEATURES=-binpkg-request-signature if binary packages must be signed)."
}
