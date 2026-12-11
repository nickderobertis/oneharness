#!/usr/bin/env bash
# Hermetic check for the live skill case of oh_events_assert
# (scripts/e2e-lib.sh). An ONEHARNESS_BIN wrapper points each harness at the
# mock harness, which replays that harness's live recording
# (tests/fixtures/<id>-skill-{invoked,not-invoked}.jsonl) with the marker the
# phase planted swapped in for the recorded one.
# llmlint: ignore-file[e2e_not_mocked] This drives the live suite's own phase and the real built oneharness CLI; only the harness process is the mock, replaying the real CLIs' recorded transcripts at the existing --bin seam, because no installed harness can be made to fail a skill load or invoke a skill unasked on demand. scripts/e2e-qwen.sh, e2e-opencode.sh and e2e-cursor.sh run the same phase against the real harnesses.
set -euo pipefail

case $(uname -s) in
  MINGW* | MSYS* | CYGWIN*)
    echo "check-skill-case: skipped on Windows because this Unix behavioral harness relies on an extensionless executable wrapper" >&2
    exit 0
    ;;
esac

fail() {
  echo "check-skill-case: $1" >&2
  echo "  Re-run with: bash -x scripts/check-skill-case.sh" >&2
  exit 1
}

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" ||
  fail "could not resolve the repository root from ${BASH_SOURCE[0]}; run this script by its path inside a readable checkout"

command -v jq >/dev/null 2>&1 || fail "jq is not installed; the live helpers parse oneharness's report with it"
command -v git >/dev/null 2>&1 || fail "git is not installed; the phase makes its skill project a repository"
oh="$root/target/debug/oneharness"
mock="$root/target/debug/oneharness-mock-harness"
[ -x "$oh" ] || fail "the built oneharness binary is missing at $oh; run 'just build' and retry"
[ -x "$mock" ] || fail "the built mock harness is missing at $mock; run 'just build-mock-harness' and retry"

tmp="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
  fail "could not create a scratch directory under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
trap 'rm -rf "$tmp" || echo "check-skill-case: could not remove $tmp; delete it by hand" >&2' EXIT

mkdir -p "$tmp/bin" "$tmp/sandboxes" || fail "could not create directories under $tmp; check that it is writable"
# SKILL_TEST_CONTROL says what the control turn replays: `not-invoked` (its
# own recording), `invoked` (the invoking one), or `failed` (an error exit).
# SKILL_TEST_INVOKING does the same for the turn that asks about tides.
cat >"$tmp/bin/oneharness" <<'WRAPPER' || fail "could not write the oneharness wrapper under $tmp/bin; check that it is writable"
#!/usr/bin/env bash
set -euo pipefail
args=() harness="" prompt=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --harness)
      harness="$2"
      args+=(--harness "$2" --bin "$2=$SKILL_TEST_MOCK")
      shift 2
      ;;
    --prompt)
      prompt="$2"
      args+=("$1" "$2")
      shift 2
      ;;
    *)
      args+=("$1")
      shift
      ;;
  esac
done
case "$prompt" in
  *"Marrow Cove"*) replay="$SKILL_TEST_INVOKING" ;;
  *) replay="$SKILL_TEST_CONTROL" ;;
esac
if [ "$replay" = failed ]; then
  export MOCK_EXIT=1 MOCK_STDERR="the provider refused the request: quota exhausted"
else
  marker="$(printf '%s' "$prompt" | grep -oE 'ONEHARNESS-LIVE-[0-9]+' | head -n 1)"
  recording="$SKILL_TEST_FIXTURES/$harness-skill-$replay.jsonl"
  # Command substitution drops the recording's final line feed; keep it.
  MOCK_STDOUT="$(sed -E "s/ONEHARNESS-LIVE-[0-9]+/$marker/g" "$recording" && printf x)" || {
    echo "check-skill-case wrapper: could not read the recording $recording; check that tests/fixtures holds it" >&2
    exit 2
  }
  MOCK_STDOUT="${MOCK_STDOUT%x}"
  export MOCK_STDOUT
fi
exec "$SKILL_TEST_ONEHARNESS" "${args[@]}"
WRAPPER
chmod +x "$tmp/bin/oneharness" || fail "could not make $tmp/bin/oneharness executable"

# Runs the phase for one harness as its live script calls it; sets `out` to
# its stderr and `rc` to its exit status.
#   $1 harness id, $2 what the control turn replays, $3 what the invoking turn
#   replays, $4 the transcript directory
run_phase() {
  local id="$1" source="" extra=""
  case "$id" in
    qwen) source="stream-json:content-blocks" extra=--events ;;
    opencode) source="json:opencode-parts" ;;
    cursor) source="stream-json:cursor-tool-calls" ;;
  esac
  rc=0
  out="$(
    env -u OH_E2E_NO_SKIP -u OH_E2E_TELEMETRY_FILE -u OH_MODEL \
      TMPDIR="$tmp/sandboxes" ONEHARNESS_BIN="$tmp/bin/oneharness" OH_E2E_TRANSCRIPT_DIR="$4" \
      SKILL_TEST_ONEHARNESS="$oh" SKILL_TEST_MOCK="$mock" SKILL_TEST_FIXTURES="$root/tests/fixtures" \
      SKILL_TEST_CONTROL="$2" SKILL_TEST_INVOKING="$3" \
      bash -c "set -euo pipefail; source '$root/scripts/e2e-lib.sh'; oh_events_assert $id '$source' $extra" 2>&1 >/dev/null
  )" || rc=$?
}

# Fails unless the phase's output holds `$2`.
#   $1 what the case is, for the failure message, $2 the text
expect_output() {
  case "$out" in
    *"$2"*) ;;
    *) fail "$1: the phase's output does not hold '$2'; it printed:
$out" ;;
  esac
}

# Fails unless the kept transcript `$2` holds the recording `$3`'s records,
# with whichever marker that turn was given. Records are compared as JSON, key
# order aside: what reaches the report is each record oneharness read.
#   $1 harness id, $2 the kept transcript, $3 the recording's case
expect_transcript() {
  local kept="$2" recording="$root/tests/fixtures/$1-skill-$3.jsonl" marker
  [ -f "$kept" ] || fail "$1: the phase kept no transcript at $kept; it printed:
$out"
  marker="$(grep -oE 'ONEHARNESS-LIVE-[0-9]+' "$kept" | head -n 1)" ||
    fail "$1: the kept transcript $kept holds no marker; it is not the turn the phase drove"
  sed -E "s/ONEHARNESS-LIVE-[0-9]+/$marker/g" "$recording" | jq -cS . >"$tmp/expected.jsonl" ||
    fail "$1: could not read the recording $recording as JSON lines into $tmp/expected.jsonl"
  jq -cS . "$kept" >"$tmp/kept.jsonl" ||
    fail "$1: the kept transcript $kept is not JSON lines; it is not the harness's stdout"
  cmp -s "$tmp/expected.jsonl" "$tmp/kept.jsonl" ||
    fail "$1: the kept transcript $kept does not hold the harness's stdout records (expected those of $recording with marker $marker)"
}

# No scratch file or directory the phase made under TMPDIR survives it.
#   $1 what the phase just did, for the failure message
assert_no_leftovers() {
  local leftover
  leftover="$(find "$tmp/sandboxes" -mindepth 1 -maxdepth 1)" ||
    fail "could not list $tmp/sandboxes to check the phase removed its scratch space"
  [ -z "$leftover" ] || fail "the phase left scratch space behind after $1: $leftover"
}

# Each harness's live recordings pass the phase, which keeps both turns'
# stdout.
for id in qwen opencode cursor; do
  run_phase "$id" not-invoked invoked "$tmp/transcripts"
  [ "$rc" -eq 0 ] || fail "$id: its live recordings must pass the skill case (exit 0), got exit $rc. Its output:
$out"
  expect_output "$id" "PASS: $id surfaced"
  expect_output "$id" 'skills_invoked=["oh-live-tide-table"], control turn []'
  expect_transcript "$id" "$tmp/transcripts/$id-skill-invoked.out" invoked
  expect_transcript "$id" "$tmp/transcripts/$id-skill-not-invoked.out" not-invoked
done
assert_no_leftovers "the passing turns"

# A control turn that shows the skill invoked fails the phase, naming it.
run_phase qwen invoked invoked "$tmp/transcripts"
[ "$rc" -eq 1 ] || fail "a control turn that invoked the skill must fail the phase (exit 1), got exit $rc. Its output:
$out"
expect_output "a control turn that invoked the skill" \
  'FAIL: qwen: the turn that never asked about tides reported skills_invoked=["oh-live-tide-table"], not []'

# A control turn that ended in an error fails the phase with its status and
# the harness's own stderr, and its stdout is still kept.
rm -rf "$tmp/transcripts" || fail "could not clear $tmp/transcripts between cases"
run_phase opencode failed invoked "$tmp/transcripts"
[ "$rc" -eq 1 ] || fail "a control turn that failed must fail the phase (exit 1), got exit $rc. Its output:
$out"
expect_output "a failed control turn" "FAIL: opencode: the skill case's control turn"
expect_output "a failed control turn" "did not complete (status=nonzero)"
expect_output "a failed control turn" "the provider refused the request: quota exhausted"
[ -f "$tmp/transcripts/opencode-skill-not-invoked.out" ] ||
  fail "a failed control turn's stdout must still be kept, at $tmp/transcripts/opencode-skill-not-invoked.out"

# A turn that asked about tides and shows no skill invoked fails the phase.
run_phase cursor not-invoked not-invoked "$tmp/transcripts"
[ "$rc" -eq 1 ] || fail "an invoking turn that shows no invocation must fail the phase (exit 1), got exit $rc. Its output:
$out"
expect_output "an invoking turn with no invocation" "FAIL: cursor: skills_invoked is [], without oh-live-tide-table"

# A transcript directory that cannot be made costs the transcript, never the
# verdict: the phase still passes and says what it could not keep.
: >"$tmp/not-a-directory" || fail "could not write $tmp/not-a-directory"
run_phase cursor not-invoked invoked "$tmp/not-a-directory/transcripts"
[ "$rc" -eq 0 ] || fail "a transcript directory that cannot be made must not fail the phase (exit 0), got exit $rc. Its output:
$out"
expect_output "an unwritable transcript directory" "could not keep the cursor skill-invoked transcript under $tmp/not-a-directory/transcripts"
expect_output "an unwritable transcript directory" "PASS: cursor surfaced"

# A transcript that cannot be written where its directory exists (here a
# directory stands at its path) is likewise only noted, and the other turn's
# transcript is still kept.
mkdir -p "$tmp/blocked/cursor-skill-invoked.out" || fail "could not create $tmp/blocked/cursor-skill-invoked.out"
run_phase cursor not-invoked invoked "$tmp/blocked"
[ "$rc" -eq 0 ] || fail "a transcript that cannot be written must not fail the phase (exit 0), got exit $rc. Its output:
$out"
expect_output "an unwritable transcript" "could not keep the cursor skill-invoked transcript under $tmp/blocked"
expect_output "an unwritable transcript" "PASS: cursor surfaced"
expect_transcript cursor "$tmp/blocked/cursor-skill-not-invoked.out" not-invoked
# With no transcript directory named, the phase keeps nothing and still passes.
: >"$tmp/before-unset" || fail "could not write $tmp/before-unset"
run_phase qwen not-invoked invoked ""
[ "$rc" -eq 0 ] || fail "a phase with no transcript directory must pass (exit 0), got exit $rc. Its output:
$out"
case "$out" in
  *"could not keep"*) fail "a phase with no transcript directory must not try to keep one; it printed:
$out" ;;
esac
kept="$(find "$tmp" "$root/target" -maxdepth 3 -name 'qwen-skill-*.out' -newer "$tmp/before-unset")" ||
  fail "could not search $tmp and $root/target for a kept transcript"
[ -z "$kept" ] || fail "a phase with no transcript directory kept one anyway: $kept"
assert_no_leftovers "the failing turns"
