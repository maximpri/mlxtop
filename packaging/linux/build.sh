#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Offline builder. Inputs are checked release archives, never a user checkout.
set -euo pipefail
export LC_ALL=C
export VERSION=${1:?stable version required}
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
export GNUPGHOME=/tmp/gnupg
mkdir -m 700 "$GNUPGHOME"
gpg --batch --import /keys/linux.asc
gpg --export --armor > /out/mlxtop.asc
openssl rsa -in /keys/alpine.rsa -pubout > /out/mlxtop.rsa.pub
cmp /config/mlxtop.asc /out/mlxtop.asc
cmp /config/mlxtop.rsa.pub /out/mlxtop.rsa.pub
sign() { gpg --batch --detach-sign "$1"; }
mkdir -p /out/{apt/pool,rpm,appimage}
rpm --import /out/mlxtop.asc
for cpu in x86_64 aarch64; do
    export GOARCH=amd64
    if [[ $cpu == aarch64 ]]; then export GOARCH=arm64; fi
    arch_dir="/out/arch/$cpu"
    apk_dir="/out/alpine/$cpu"
    mkdir -p "$arch_dir" "$apk_dir"
    target="$cpu-unknown-linux-musl"
    folder="mlxtop-$VERSION-$target"
    tar -C /tmp -xzf "/in/$folder.tar.gz"
    cd "/tmp/$folder"
    jq -e --arg version "$VERSION" --arg target "$target" \
        '.version == $version and .target == $target' BUILD-INFO.json >/dev/null
    echo "$(jq -r .binary_sha256 BUILD-INFO.json)  mlxtop" | sha256sum -c -
    package() { nfpm package -f /config/nfpm.yaml -p "$1" -t "$2"; }
    package deb "/out/apt/pool/mlxtop_${VERSION}-1_$GOARCH.deb"
    rpm_file="/out/rpm/mlxtop-$VERSION-1.$cpu.rpm"
    package rpm "$rpm_file"
    rpmkeys --checksig "$rpm_file"
    package apk "$apk_dir/mlxtop-$VERSION-r1.apk"
    package archlinux "$arch_dir/mlxtop-$VERSION-1-$cpu.pkg.tar.zst"
    (
        cd "$apk_dir"
        loader=(/opt/apk/ld-musl*)
        "${loader[0]}" --library-path /opt/apk /opt/apk/apk --keys-dir /out index -o /tmp/index.tar.gz ./*.apk
        openssl dgst -sha1 -sign /keys/alpine.rsa -out .SIGN.RSA.mlxtop.rsa.pub /tmp/index.tar.gz
        tar --format=ustar --blocking-factor=1 -cf - .SIGN.RSA.mlxtop.rsa.pub | head -c 1024 | gzip -n > APKINDEX.tar.gz
        cat /tmp/index.tar.gz >> APKINDEX.tar.gz
        rm .SIGN.RSA.mlxtop.rsa.pub
    )
    (
        cd "$arch_dir"
        sign ./*.pkg.tar.zst
        repo-add mlxtop.db.tar.gz ./*.pkg.tar.zst
        for type in db files; do
            cp --remove-destination "mlxtop.$type.tar.gz" "mlxtop.$type"
            sign "mlxtop.$type"
        done
    )
    # The type 2 runtime mounts this filesystem and invokes AppRun.
    mkdir AppDir
    cp mlxtop AppDir/AppRun
    cp -R licenses LICENSE THIRD_PARTY_NOTICES.md scripts AppDir/
    cp /config/mlxtop.{desktop,svg} AppDir/
    ln -s mlxtop.svg AppDir/.DirIcon
    image="/out/appimage/mlxtop-$cpu.AppImage"
    cp "/runtime-$cpu" "$image"
    mksquashfs AppDir /tmp/data.sqfs -noappend -quiet -processors 2
    cat /tmp/data.sqfs >> "$image"
    chmod 755 "$image"
    sign "$image"
    rm /tmp/data.sqfs
done

cd /out/apt
for arch in amd64 arm64; do
    dir="dists/stable/main/binary-$arch"
    mkdir -p "$dir"
    apt-ftparchive --arch "$arch" packages pool > "$dir/Packages"
    gzip -nc "$dir/Packages" > "$dir/Packages.gz"
done
apt-ftparchive -o APT::FTPArchive::Release::Origin=mlxtop \
    -o APT::FTPArchive::Release::Suite=stable -o APT::FTPArchive::Release::Codename=stable \
    -o APT::FTPArchive::Release::Components=main -o 'APT::FTPArchive::Release::Architectures=amd64 arm64' \
    release dists/stable > /tmp/Release
cd dists/stable
cp /tmp/Release .
gpg --batch --clearsign -o InRelease Release
gpg --batch -a -b -o Release.gpg Release
cd /out/rpm
createrepo_c --compatibility --no-database .
gpg --batch -a -b repodata/repomd.xml
cd /out
cp /config/mlxtop.repo .
cp "/tmp/$folder/licenses/DEPENDENCIES.json" dependencies.json
bash /config/recipes.sh
jq --arg version "$VERSION" '{
    bomFormat:"CycloneDX",specVersion:"1.5",version:1,
    metadata:{component:{type:"application",name:"mlxtop",version:$version}},
    components:map({type:"library",name,version,purl:("pkg:cargo/"+.name+"@"+.version)})
}' dependencies.json > sbom.cdx.json
echo "$VERSION" > VERSION
find . -type f -print0 | sort -z | xargs -0 sha256sum > /tmp/SHA256SUMS
mv /tmp/SHA256SUMS .
sign SHA256SUMS
