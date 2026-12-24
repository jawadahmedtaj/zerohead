#!/usr/bin/env bash
# Runs the failed jobs of a release again when all that went wrong is that GitHub had no machine for
# them. Only `.github/workflows/release-retry.yml` runs it.
#
#   scripts/release-retry.sh <run id> <attempt>
#
# GitHub gives up on a job that waited 15 minutes for a machine ("The job was not acquired by Runner
# of type hosted"). Such a job ends cancelled or failed with no runner and no steps. A job that ran
# and failed has both; with even one of those nothing is run again, since the same fault would only
# happen again. Needs `gh`, GH_TOKEN (actions: write) and GITHUB_REPOSITORY.
set -euo pipefail

run="${1:?usage: scripts/release-retry.sh <run id> <attempt>}"
attempt="${2:?usage: scripts/release-retry.sh <run id> <attempt>}"

# One line per job that did not succeed: "waited" or "ran", a tab, and its name.
bad="$(gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$run/attempts/$attempt/jobs?per_page=100" --jq '
  .jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and .conclusion != "neutral")
  | (if (.runner_id // 0) == 0 and (.steps | length) == 0 then "waited" else "ran" end) + "\t" + .name')"

if [ -z "$bad" ]; then
  echo "No job of attempt $attempt failed. Nothing to run again."
elif grep -q '^ran' <<<"$bad"; then
  echo "These jobs ran and failed, so nothing is run again:"
  sed -n 's/^ran\t/  /p' <<<"$bad"
else
  echo "GitHub had no machine for these jobs; they are run again:"
  sed -n 's/^waited\t/  /p' <<<"$bad"
  gh api --method POST "repos/$GITHUB_REPOSITORY/actions/runs/$run/rerun-failed-jobs" >/dev/null
fi
