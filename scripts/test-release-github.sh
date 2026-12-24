#!/usr/bin/env bash
# Tests scripts/release-github.sh with a stand-in `gh` that keeps the release in a file. It contacts
# nothing.
#
#   scripts/test-release-github.sh
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/release-github.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
mkdir "$tmp/bin"
cat >"$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo "$2" >>"$STATE/calls"
file=""
prev=""
for a in "$@"; do [ "$prev" = --notes-file ] && file="$a"; prev="$a"; done
case "$1 $2" in
  "release view") [ -f "$STATE/body" ] || exit 1; cat "$STATE/body" ;;
  "release create") [ ! -f "$STATE/body" ] || exit 1; cp "$file" "$STATE/body" ;;
  "release edit") [ -f "$STATE/body" ] || exit 1; cp "$file" "$STATE/body" ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$tmp/bin/gh"
printf '### Added\n- A thing.\n' >"$tmp/notes"

run() { # run <linux sum> <macos sum> <windows sum>
  : >"$tmp/calls"
  out="$(PATH="$tmp/bin:$PATH" STATE="$tmp" GITHUB_REPOSITORY=o/r SHA256_LINUX="$1" SHA256_MACOS="$2" SHA256_WINDOWS="$3" \
    "$script" 0.2.0 "$tmp/notes" 2>&1)"
  rc=$?
}
check() {
  local name="$1"
  shift
  if "$@"; then echo "PASS $name"; else echo "FAIL $name"; echo "$out" | sed 's/^/  | /'; failures=$((failures + 1)); fi
}
rows() { grep -c '^| \[zerohead-0.2.0-' "$tmp/body"; }
did() { tail -n 1 "$tmp/calls"; }
later='Each platform is listed here once it is published.'

run "" "" ""
check "with nothing published there is no release" [ "$rc" = 1 -a ! -e "$tmp/body" ]
run aaa "" ccc
check "a release without macOS lists the two that are published" [ "$rc" = 0 -a "$(did)" = create -a "$(rows)" = 2 ]
check "and says the table grows" grep -qF "$later" "$tmp/body"
check "and has the notes" grep -qF -- '- A thing.' "$tmp/body"
run aaa "" ccc
check "the same again changes nothing" [ "$rc" = 0 -a "$(did)" = view ]
run aaa bbb ccc
check "macOS is added when it is published" [ "$rc" = 0 -a "$(did)" = edit -a "$(rows)" = 3 ]
check "with its own checksum" grep -qF 'zerohead-0.2.0-macos-aarch64.tar.gz) | `bbb` |' "$tmp/body"
check "and nothing more to come" [ "$(grep -cF "$later" "$tmp/body")" = 0 ]
echo "by hand" >>"$tmp/body"
run aaa bbb ccc
check "words edited by hand stay" [ "$rc" = 0 -a "$(did)" = view -a "$(tail -n 1 "$tmp/body")" = "by hand" ]

[ "$failures" -eq 0 ] || { echo "$failures check(s) failed."; exit 1; }
echo "All release-github checks passed."
