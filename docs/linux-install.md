# Install mlxtop on Linux

The mlxtop project publishes stable packages for x86_64 and ARM64. Add the
repository for your distribution once. Future versions arrive through normal
system upgrades. This setup leaves your unattended upgrade policy unchanged.

Use a directory you own for downloads. Install `curl` and `ca-certificates`
first on minimal images. For RPM key prompts, verify the signing fingerprint
**8746 3AB3 986C 1179 1373 B4E6 2D4B 56A7 39AD AA54**.

## Ubuntu and Debian

```sh
curl -fsSLO https://maximpri.github.io/mlxtop/linux/mlxtop.asc &&
echo 'd68c1574b490c40d61f61d017e57b5895c9490ede9c7db59234b16ddedbf2de2  mlxtop.asc' | sha256sum -c - &&
sudo install -d -m 0755 /etc/apt/keyrings &&
sudo install -m 0644 mlxtop.asc /etc/apt/keyrings/mlxtop.asc
echo 'deb [signed-by=/etc/apt/keyrings/mlxtop.asc] https://maximpri.github.io/mlxtop/linux/apt stable main' | sudo tee /etc/apt/sources.list.d/mlxtop.list
sudo apt update && sudo apt install mlxtop
```

## Fedora and RHEL

Use the same DNF repository on Rocky Linux, AlmaLinux and CentOS Stream.

```sh
curl -fsSLO https://maximpri.github.io/mlxtop/linux/mlxtop.repo &&
echo 'd9e1e380541b984e7eeab4c21517af61d6ca0e401ea7142f83a24e49b242ae51  mlxtop.repo' | sha256sum -c - &&
sudo install -m 0644 mlxtop.repo /etc/yum.repos.d/mlxtop.repo
sudo dnf install mlxtop
```

## openSUSE

```sh
curl -fsSLO https://maximpri.github.io/mlxtop/linux/mlxtop.repo &&
echo 'd9e1e380541b984e7eeab4c21517af61d6ca0e401ea7142f83a24e49b242ae51  mlxtop.repo' | sha256sum -c - &&
sudo install -m 0644 mlxtop.repo /etc/zypp/repos.d/mlxtop.repo
sudo zypper refresh mlxtop && sudo zypper install mlxtop
```

## Arch Linux

```sh
curl -fsSLO https://maximpri.github.io/mlxtop/linux/mlxtop.asc &&
echo 'd68c1574b490c40d61f61d017e57b5895c9490ede9c7db59234b16ddedbf2de2  mlxtop.asc' | sha256sum -c - &&
sudo pacman-key --add mlxtop.asc &&
sudo pacman-key --lsign-key 87463AB3986C11791373B4E62D4B56A739ADAA54
```

Append this block once to `/etc/pacman.conf`. Keep `$arch` literal.

```ini
[mlxtop]
SigLevel = Required
Server = https://maximpri.github.io/mlxtop/linux/arch/$arch
```

```sh
sudo pacman -Syu mlxtop
```

For a local build with `makepkg -si`, review the [PKGBUILD](https://maximpri.github.io/mlxtop/linux/aur/PKGBUILD) first.

## Alpine

Run as root.

```sh
wget -O mlxtop.rsa.pub https://maximpri.github.io/mlxtop/linux/mlxtop.rsa.pub &&
echo '979ad68efed86921fcb567a1d5274b57de9c0cc422cf059a62e561a8961926c3  mlxtop.rsa.pub' | sha256sum -c - &&
cp mlxtop.rsa.pub /etc/apk/keys/
repo=https://maximpri.github.io/mlxtop/linux/alpine
grep -Fxq "$repo" /etc/apk/repositories || echo "$repo" >> /etc/apk/repositories
apk add -U mlxtop
```

## AppImage

No root access required. Use GnuPG to check the signature before running.

```sh
base=https://maximpri.github.io/mlxtop/linux
image="mlxtop-$(uname -m).AppImage"
curl -fsSLO "$base/mlxtop.asc" &&
echo 'd68c1574b490c40d61f61d017e57b5895c9490ede9c7db59234b16ddedbf2de2  mlxtop.asc' | sha256sum -c - &&
gpg --dearmor < mlxtop.asc > mlxtop.gpg &&
curl -fsSLO "$base/appimage/$image" &&
curl -fsSLO "$base/appimage/$image.sig" &&
gpgv --keyring ./mlxtop.gpg "$image.sig" "$image" &&
chmod +x "$image" && "./$image"
```

Without FUSE, run `"./$image" --appimage-extract-and-run`. Repeat the download
and verification to update.

## Gentoo

The project provides a local overlay for Portage. Download it as a regular user
with Git, then review the ebuild before installing. The overlay uses testing
keywords (`~amd64` or `~arm64`).

```sh
git clone --depth 1 --filter=blob:none --sparse -b gh-pages https://github.com/maximpri/mlxtop.git mlxtop-packages
cd mlxtop-packages
git sparse-checkout set linux/gentoo
cat linux/gentoo/sys-process/mlxtop-bin/*.ebuild
```

```sh
sudo mkdir -p /etc/portage/repos.conf /var/db/repos/mlxtop
sudo cp -R linux/gentoo/. /var/db/repos/mlxtop/
printf '[mlxtop]\nlocation = /var/db/repos/mlxtop\nauto-sync = no\n' | sudo tee /etc/portage/repos.conf/mlxtop.conf
sudo emerge -av sys-process/mlxtop-bin
```

To refresh the overlay, run `git pull --ff-only`, review and copy the new
files, then run `sudo emerge -avu sys-process/mlxtop-bin`.

## Nix

With flakes enabled, build from the project's main branch.

```sh
nix run github:maximpri/mlxtop
```

## Check your installation

Run `mlxtop doctor` to check detection, then `mlxtop` to open the dashboard.
If you switched from the shell installer, check `type -a mlxtop` for an older
copy in `~/.local/bin` ahead of `/usr/bin`. Use your package manager to
upgrade or remove a managed installation. Avoid running `sudo mlxtop update`
over a packaged binary.

For GPU readings, make sure `nvidia-smi` works or the AMD `amdgpu` driver is
loaded. See [sensor troubleshooting](USER_GUIDE.md#platform-workarounds).
