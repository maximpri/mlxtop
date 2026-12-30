# Distributed under the terms of the GNU General Public License v2
EAPI=8
DESCRIPTION="Terminal monitor for local inference servers and GPU workloads"
HOMEPAGE="https://github.com/maximpri/mlxtop"
BASE_URI="${HOMEPAGE}/releases/download/v${PV}/mlxtop-${PV}"
SRC_URI="
    amd64? ( ${BASE_URI}-x86_64-unknown-linux-musl.tar.gz )
    arm64? ( ${BASE_URI}-aarch64-unknown-linux-musl.tar.gz )
"
S="${WORKDIR}"
LICENSE="MIT"
SLOT="0"
KEYWORDS="~amd64 ~arm64"
RESTRICT="strip"
RDEPEND="!sys-process/mlxtop"
src_install() {
    local cpu=x86_64
    use arm64 && cpu=aarch64
    cd "mlxtop-${PV}-${cpu}-unknown-linux-musl" || die
    dobin mlxtop
    dodoc LICENSE THIRD_PARTY_NOTICES.md
    docompress -x "/usr/share/doc/${PF}/licenses"
    dodoc -r licenses
    insinto /usr/share/mlxtop
    doins scripts/record_usage.py
}
