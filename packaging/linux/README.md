# Linux package maintenance

See the [installation guide](../../docs/linux-install.md) for user commands.

The Linux packages workflow follows a successful tag-based Release run.
It checks that the latest stable release commit is on main and matches the
triggering commit. A manual run on main signs and tests without publishing
unless you select **Publish the verified repository to GitHub Pages**.

The builder checks both musl archives against the release checksums and
checks each executable against its build metadata. It packages them offline
in Docker. The test matrix installs the previous version when available,
upgrades, checks a simulated workload, removes the package and runs the
AppImage. Publication replaces only the linux directory on gh-pages.

## Signing

Keep the private keys outside the checkout. The GitHub Actions secrets
`MLXTOP_LINUX_SIGNING_KEY` (armored private OpenPGP key) and
`MLXTOP_ALPINE_SIGNING_KEY` (PEM RSA key) must match the public files here.
Rotate the OpenPGP key before 2029-12-29. Distribute replacement trust
material to existing users before switching signatures. Update the pinned
hashes and fingerprint in the installation guide with any key or repo change.

## Local verification

Use a disposable, private directory with just `linux.asc` and `alpine.rsa`
for the keys. The input directory needs both release tarballs and SHA256SUMS.
Use Docker with amd64 and arm64 support. Run from the project root.

```sh
packaging/linux/repository.sh "$version" "$inputs" "$keys" "$output"
packaging/linux/test.sh "$output" "$previous"
```

Omit the last argument when no previous repository is available. The
output includes the signed SHA256SUMS manifest, dependency inventory,
Arch build recipe and Gentoo overlay. Publishing to third-party registries
is separate. The experimental Snap recipe can be built with `snapcraft` on
a supported Linux host. Check sensor visibility under strict confinement
before distributing a Snap.
