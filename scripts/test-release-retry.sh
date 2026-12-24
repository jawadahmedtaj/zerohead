#!/usr/bin/env bash
# Tests scripts/release-retry.sh with a stand-in `gh` that answers with a job list from a file, in
# the shape GitHub gives. It contacts nothing. Needs jq.
#
#   scripts/test-release-retry.sh
set -uo pipefail
command -v jq >/dev/null || { echo "jq is not installed (GitHub's runners have it)" >&2; exit 2; }

script="$(cd "$(dirname "$0")" && pwd)/release-retry.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
mkdir "$tmp/bin"
cat >"$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *"--method POST"*rerun-failed-jobs*) echo rerun >>"$STATE/calls" ;;
  *"/attempts/2/jobs"*) [ -z "${GH_FAIL:-}" ] || exit 1; jq -r "${@: -1}" "$STATE/jobs" ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$tmp/bin/gh"

job() { # job <name> <conclusion> <runner id> <steps>
  printf '{"name":"%s","conclusion":"%s","runner_id":%s,"steps":%s}' "$@"
}
run() { # run <job>...
  local IFS=,
  echo "{\"jobs\":[$*]}" >"$tmp/jobs"
  : >"$tmp/calls"
  out="$(PATH="$tmp/bin:$PATH" STATE="$tmp" GH_FAIL="${GH_FAIL:-}" GITHUB_REPOSITORY=o/r "$script" 1 2 2>&1)"
  rc=$?
}
check() {
  local name="$1"
  shift
  if "$@"; then echo "PASS $name"; else echo "FAIL $name"; echo "$out" | sed 's/^/  | /'; failures=$((failures + 1)); fi
}
reruns() { grep -c . "$tmp/calls"; }

linux="$(job 'Linux / Linux x86_64' success 7 '[{"name":"Build"}]')"
waited="$(job 'macOS / macOS Apple Silicon' cancelled 0 '[]')"
skipped="$(job 'Sign macOS' skipped 0 '[]')"
broken="$(job 'Windows / Windows x64' failure 9 '[{"name":"Build"}]')"

run "$linux" "$waited" "$skipped"
check "a job that got no machine is run again" [ "$rc" = 0 -a "$(reruns)" = 1 ]
check "and is named" grep -q 'macOS Apple Silicon' <<<"$out"
run "$linux" "$(job macOS cancelled null '[]')"
check "also when GitHub gives no runner id at all" [ "$rc" = 0 -a "$(reruns)" = 1 ]
run "$linux" "$broken" "$skipped"
check "a job that ran and failed is not run again" [ "$rc" = 0 -a "$(reruns)" = 0 ]
run "$waited" "$broken"
check "nor is anything when both happened" [ "$rc" = 0 -a "$(reruns)" = 0 ]
run "$linux" "$skipped"
check "nothing failed, nothing is run again" [ "$rc" = 0 -a "$(reruns)" = 0 ]
GH_FAIL=1 run "$waited"
check "a question GitHub does not answer runs nothing again" [ "$rc" != 0 -a "$(reruns)" = 0 ]

[ "$failures" -eq 0 ] || { echo "$failures check(s) failed."; exit 1; }
echo "All release-retry checks passed."
