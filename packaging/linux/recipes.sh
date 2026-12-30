#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Version-pinned community recipes use the same two archives as nFPM.
set -euo pipefail
mkdir -p /out/aur /out/gentoo/{profiles,metadata,sys-process/mlxtop-bin}
echo mlxtop > /out/gentoo/profiles/repo_name
printf 'masters = gentoo\nthin-manifests = true\n' > /out/gentoo/metadata/layout.conf
dest=/out/gentoo/sys-process/mlxtop-bin
cp /config/mlxtop-bin.ebuild "$dest/mlxtop-bin-$VERSION.ebuild"
cd /in
for arch in x86_64 aarch64; do
    name="mlxtop-$VERSION-$arch-unknown-linux-musl.tar.gz"
    echo "DIST $name $(stat -c %s "$name") BLAKE2B $(b2sum "$name" | cut -d' ' -f1) SHA512 $(sha512sum "$name" | cut -d' ' -f1)" >> "$dest/Manifest"
done
sha() { sha256sum "mlxtop-$VERSION-$1-unknown-linux-musl.tar.gz" | cut -d' ' -f1; }
sed -e "s/@VERSION@/$VERSION/g" -e "s/@X86@/$(sha x86_64)/" -e "s/@ARM@/$(sha aarch64)/" \
    /config/PKGBUILD.in > /out/aur/PKGBUILD
cd /out/aur
chmod 755 /out
runuser -u nobody -- makepkg --printsrcinfo > .SRCINFO
