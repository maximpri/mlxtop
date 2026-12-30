#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Keep the interactive demo and all other Pages files unchanged.
set -euo pipefail
repo=$(cd "${1:?repository directory}" && pwd -P)
config=$(cd "$(dirname "$0")" && pwd -P)
version=$(cat "$repo/VERSION")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ $(gh api repos/maximpri/mlxtop/releases/latest --jq .tag_name) == "v$version" ]]
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
(
    cd "$repo"
    cmp mlxtop.asc "$config/mlxtop.asc"
    gpg --dearmor < mlxtop.asc > "$tmp/pub.gpg"
    gpgv --keyring "$tmp/pub.gpg" SHA256SUMS.sig SHA256SUMS
    shasum -a 256 -c SHA256SUMS
)
git fetch origin refs/heads/gh-pages
parent=$(git rev-parse FETCH_HEAD)
export GIT_INDEX_FILE="$tmp/index"
git read-tree "$parent"
git ls-files -z linux/ | git update-index -z --force-remove --stdin
while IFS= read -r -d '' path; do
    rel=${path#"$repo/"}
    mode=100644
    if [[ $rel == *.AppImage ]]; then mode=100755; fi
    git update-index --add --cacheinfo "$mode,$(git hash-object -w "$path"),linux/$rel"
done < <(find "$repo" -type f -print0)
tree=$(git write-tree)
git diff --quiet "$parent" "$tree" && exit 0
commit=$(git commit-tree "$tree" -p "$parent" -m "Publish signed Linux packages for mlxtop $version")
git push origin "$commit:refs/heads/gh-pages"
