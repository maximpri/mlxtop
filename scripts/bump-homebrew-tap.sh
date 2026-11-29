#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Open the Homebrew tap's version-bump pull request for a released tag:
# point the formula at the tag's source archive and drop the bottle block, so
# the tap's CI rebuilds the bottles and publishes them when they pass.
#
# The Release workflow runs this after publishing a final release. By hand:
#   scripts/bump-homebrew-tap.sh vX.Y.Z [--dry-run]
#
# git and gh use the token in GH_TOKEN, or gh's own login when it is unset;
# it needs to push branches and open pull requests on the tap.
set -euo pipefail

usage() {
    printf 'Usage: %s vX.Y.Z [--dry-run]\n' "$0" >&2
    exit 1
}
[[ $# == 1 || ($# == 2 && $2 == --dry-run) ]] || usage
tag=$1
dry_run=${2:-}
version="${tag#v}"
[[ "$tag" == v* && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
    printf 'Not a final release tag: %s\n' "$tag" >&2
    exit 1
}

source_repo="${SOURCE_REPO:-maximpri/mlxtop}"
tap_repo="${TAP_REPO:-maximpri/homebrew-tap}"
formula=Formula/mlxtop.rb
branch="mlxtop-$version"
url="https://github.com/$source_repo/archive/refs/tags/$tag.tar.gz"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The archive GitHub serves for the tag is what Homebrew will download.
curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
    --output "$work/source.tar.gz" "$url"
if command -v sha256sum >/dev/null; then
    sha256="$(sha256sum "$work/source.tar.gz")"
else
    sha256="$(shasum -a 256 "$work/source.tar.gz")"
fi
sha256="${sha256%% *}"
[[ "$sha256" =~ ^[0-9a-f]{64}$ ]] || { printf 'No checksum for %s\n' "$url" >&2; exit 1; }

# gh answers git's credential request, so the token is never part of a URL.
tap_git() {
    git -c credential.helper= -c 'credential.helper=!gh auth git-credential' "$@"
}
tap_git clone --quiet --depth 1 "https://github.com/$tap_repo.git" "$work/tap"
cd "$work/tap"

if grep -Fq "\"$url\"" "$formula"; then
    printf 'The tap already has mlxtop %s.\n' "$version"
    exit 0
fi

URL="$url" SHA256="$sha256" python3 - "$formula" <<'PY'
import os
import re
import sys

path = sys.argv[1]
text = open(path, encoding="utf-8").read()
text, urls = re.subn(r'^  url "[^"]+"$', f'  url "{os.environ["URL"]}"', text, flags=re.M)
text, sums = re.subn(r'^  sha256 "[0-9a-f]{64}"$', f'  sha256 "{os.environ["SHA256"]}"', text, count=1, flags=re.M)
if (urls, sums) != (1, 1):
    sys.exit(f"{path}: expected one url and one sha256, found {urls} and {sums}")
# The bottles belong to the previous version; the tap's CI builds new ones.
text = re.sub(r"^  bottle do\n.*?^  end\n\n", "", text, count=1, flags=re.M | re.S)
open(path, "w", encoding="utf-8").write(text)
PY

git --no-pager diff --stat
if [[ -n "$dry_run" ]]; then
    git --no-pager diff
    printf 'Dry run: nothing pushed.\n'
    exit 0
fi

if [[ -n "$(tap_git ls-remote --heads origin "$branch")" ]]; then
    printf 'The tap already has a %s branch; its pull request is open or was published.\n' "$branch"
    exit 0
fi

git switch --quiet --create "$branch"
git -c user.name='github-actions[bot]' \
    -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
    commit --quiet --all --message "mlxtop $version"
tap_git push --quiet origin "$branch"
gh pr create --repo "$tap_repo" --base main --head "$branch" \
    --title "mlxtop $version" \
    --body "Version bump for the [mlxtop $tag release](https://github.com/$source_repo/releases/tag/$tag). url + sha256 bump, bottle block removed for the rebuild. The tap publishes the bottles when \`brew test-bot\` passes."
