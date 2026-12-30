#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Build a static repository from verified release downloads. Use an isolated
# key directory, separate from the input, output and Docker build context.
set -euo pipefail
config=$(cd "$(dirname "$0")" && pwd -P)
[[ $# == 4 ]] || { echo "Usage: $0 VERSION ARCHIVES DIRECTORY_WITH_KEYS NEW_OUTPUT" >&2; exit 2; }
version=$1
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
archives=$(cd "$2" && pwd -P)
keys=$(cd "$3" && pwd -P)
mkdir "$4"
dest=$(cd "$4" && pwd -P)
for cpu in x86_64 aarch64; do
    file="mlxtop-$version-$cpu-unknown-linux-musl.tar.gz"
    (
        cd "$archives"
        awk -v name="$file" '$2 == name {print}' SHA256SUMS | shasum -a 256 -c -
    )
done
docker build -t mlxtop-packaging:local "$config"
docker run --rm --network none --tmpfs /tmp:exec,size=512m \
    -v "$keys:/keys:ro" -v "$config:/config:ro" -v "$archives:/in:ro" -v "$dest:/out" \
    mlxtop-packaging:local bash /config/build.sh "$version"
