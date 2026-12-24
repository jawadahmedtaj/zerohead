#!/usr/bin/env bash
# Writes the release on GitHub: the notes, how to install, and a table of the published archives with
# their checksums. Only `.github/workflows/release.yml` runs it.
#
#   scripts/release-github.sh <version> <notes file>
#
# A platform is listed when its checksum is given in SHA256_LINUX, SHA256_MACOS or SHA256_WINDOWS
# (what scripts/release-upload.sh said was published); one with none is left out. Run again when
# another platform is published, it writes the release again with that one added. A release that
# lists every archive given is left as it is, so words edited by hand on GitHub stay. Needs `gh`,
# GH_TOKEN and GITHUB_REPOSITORY.
set -euo pipefail

version="${1:?usage: scripts/release-github.sh <version> <notes file>}"
notes="${2:?usage: scripts/release-github.sh <version> <notes file>}"
tag="v$version"
base="https://zerohead.app/download/releases/$version"

files=() rows=() missing=0
add() { # add <file> <sha256, or empty when not published>
  if [ -z "$2" ]; then
    missing=1
    return
  fi
  files+=("$1")
  rows+=("| [$1]($base/$1) | \`$2\` |")
}
add "zerohead-$version-linux-x86_64.tar.gz" "${SHA256_LINUX:-}"
add "zerohead-$version-macos-aarch64.tar.gz" "${SHA256_MACOS:-}"
add "zerohead-$version-windows-x86_64.zip" "${SHA256_WINDOWS:-}"
[ ${#files[@]} -gt 0 ] || { echo "::error::no platform of $version was published" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
{
  cat "$notes"
  printf '\n'
  printf 'Install or update on Linux or macOS (Apple Silicon):\n\n```sh\ncurl -fsSL https://zerohead.app/install.sh | sh\n```\n\n'
  printf 'Install or update on Windows, in PowerShell:\n\n```powershell\nirm https://zerohead.app/install.ps1 | iex\n```\n\n'
  [ "$missing" -eq 0 ] || printf 'Each platform is listed here once it is published.\n\n'
  printf '| Archive | SHA-256 |\n|---|---|\n'
  printf '%s\n' "${rows[@]}"
} >"$work/notes.md"

if gh release view "$tag" --repo "$GITHUB_REPOSITORY" --json body --jq .body >"$work/body" 2>/dev/null; then
  for f in "${files[@]}"; do
    if ! grep -qF "$f" "$work/body"; then
      gh release edit "$tag" --repo "$GITHUB_REPOSITORY" --notes-file "$work/notes.md"
      echo "Added what was missing to the release $tag."
      exit 0
    fi
  done
  echo "The release $tag lists every published archive already."
  exit 0
fi
gh release create "$tag" --repo "$GITHUB_REPOSITORY" --verify-tag \
  --title "zerohead $version" --notes-file "$work/notes.md"
