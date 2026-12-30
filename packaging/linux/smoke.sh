#!/bin/sh
# SPDX-License-Identifier: MIT
# Run only in a disposable container with /repo mounted read-only.
set -eu
test -f /.dockerenv
test -s /repo/VERSION
version=$(cat /repo/VERSION)
cd /tmp
case "$1" in
    apt)
        mkdir -p /etc/apt/keyrings
        rm -f /etc/apt/sources.list.d/*
        install_repo() {
            cp "$1/mlxtop.asc" /etc/apt/keyrings/
            echo "deb [signed-by=/etc/apt/keyrings/mlxtop.asc] file:$1/apt stable main" >/etc/apt/sources.list
            apt-get update
            apt-get install -y mlxtop
        }
        remove() { apt-get remove -y mlxtop; }
        ;;
    dnf)
        install_repo() {
            sed "s|https://maximpri.github.io/mlxtop/linux/|file://$1/|g" "$1/mlxtop.repo" >/etc/yum.repos.d/mlxtop.repo
            rpm --import "$1/mlxtop.asc"
            if rpm -q mlxtop; then action=upgrade; else action=install; fi
            dnf -y --refresh --repo=mlxtop "$action" mlxtop
        }
        remove() { dnf -y --repo=mlxtop remove mlxtop; }
        ;;
    zypper)
        mkdir -p /tmp/repos /tmp/services
        zypper() { command zypper --reposd-dir /tmp/repos --servicesd-dir /tmp/services "$@"; }
        install_repo() {
            sed "s|https://maximpri.github.io/mlxtop/linux/|file://$1/|g" "$1/mlxtop.repo" >/tmp/repos/mlxtop.repo
            rpm --import "$1/mlxtop.asc"
            zypper -n --gpg-auto-import-keys refresh mlxtop
            zypper -n --no-refresh install --from mlxtop mlxtop
        }
        remove() { zypper -n --no-refresh remove mlxtop; }
        ;;
    alpine)
        install_repo() {
            cp "$1/mlxtop.rsa.pub" /etc/apk/keys/
            echo "$1/alpine" >/etc/apk/repositories
            apk add --no-cache --upgrade mlxtop
        }
        remove() { apk del mlxtop; }
        ;;
    arch)
        pacman-key --init
        install_repo() {
            pacman-key --add "$1/mlxtop.asc"
            pacman-key --lsign-key "$(gpg --show-keys --with-colons "$1/mlxtop.asc" | awk -F: '/^fpr/ {print $10;exit}')"
            # pacman expands $arch when loading the file.
            # shellcheck disable=SC2016
            printf '[options]\nArchitecture = auto\nSigLevel = Required\n[mlxtop]\nServer = file://%s/arch/$arch\n' "$1" >/tmp/test.conf
            pacman --config /tmp/test.conf -Syy --noconfirm mlxtop
        }
        remove() { pacman --config /tmp/test.conf -R --noconfirm mlxtop; }
        ;;
    *) exit 2 ;;
esac
if test -s /previous/VERSION && test "$(cat /previous/VERSION)" != "$version"; then
    install_repo /previous
    test "$(mlxtop --version)" = "mlxtop $(cat /previous/VERSION)"
fi
install_repo /repo
test "$(mlxtop --version)" = "mlxtop $version"
test -s /usr/share/licenses/mlxtop/LICENSE
mlxtop doctor > doctor.txt
grep -F 'mlxtop doctor' doctor.txt
mlxtop --simulate-nvidia 2x5090,1x6000 --simulate-platform linux --simulate-at 24 --once --json > sample.json
grep -q '"poll":24' sample.json
grep -q 'RTX 5090' sample.json
grep -q '6000' sample.json
remove
test ! -e /usr/bin/mlxtop
test ! -e /usr/share/mlxtop/record_usage.py
if test "$(uname -m)" = aarch64 && test -x /arm64-AppRun; then
    test "$(/arm64-AppRun --version)" = "mlxtop $version"
else
    test "$("/repo/appimage/mlxtop-$(uname -m).AppImage" --appimage-extract-and-run --version)" = "mlxtop $version"
fi
echo "PASS $1 $(uname -m) $version"
