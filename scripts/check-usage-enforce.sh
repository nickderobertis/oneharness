#!/usr/bin/env bash
# Hermetic behavioral check for oh_usage_enforce (scripts/e2e-lib.sh).
#
# That helper is the live drift alarm for the zero-turn `usage` probe, and its
# whole value is in which report it lets pass. The distinction it has to hold is
# between a harness that is ABSENT (nothing to probe — skip) and one that is
# INSTALLED BUT SILENT (the drift it exists to catch — fail). A helper that
# collapsed those would either go green on a box with no harness or turn every
# such box red. Only a live harness can exercise it in e2e, so the branches are
# pinned here against a stubbed `oneharness` that emits a chosen report.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if ! command -v jq >/dev/null 2>&1; then
  echo "check-usage-enforce: skipped (jq is not installed; oh_usage_enforce parses its report with it)"
  exit 0
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The stub stands in for the real binary at the one boundary oh_usage_enforce
# uses: `oneharness usage` writing a report to stdout, diagnostics to stderr, and
# an exit code. Everything else in the helper is exercised for real.
cat >"$tmp/oneharness" <<'STUB'
#!/usr/bin/env bash
[ -n "${FAKE_STDOUT:-}" ] && printf '%s\n' "$FAKE_STDOUT"
[ -n "${FAKE_STDERR:-}" ] && printf '%s\n' "$FAKE_STDERR" >&2
exit "${FAKE_EXIT:-0}"
STUB
chmod +x "$tmp/oneharness"

# Every case below pins one branch of oh_usage_enforce / oh_usage_cwd_enforce, so
# every failure has the same three next actions and they live here rather than
# eighteen times over.
fail() {
  echo "check-usage-enforce: $1" >&2
  echo "  Next, in order:" >&2
  echo "    1. See the helper's whole output for the case that failed:" >&2
  echo "         bash -x scripts/check-usage-enforce.sh" >&2
  echo "    2. If the helper changed on purpose, the case above is now the stale half —" >&2
  echo "       update it in this file to the branch's new wording." >&2
  echo "    3. If it did not, the branch regressed: fix it in scripts/e2e-lib.sh, whose" >&2
  echo "       oh_usage_* helpers are the code under test here." >&2
  echo "       A SKIP where a PASS was expected usually means the stub never ran — check" >&2
  echo "       the FAKE_* variables the failing case sets." >&2
  exit 1
}

# Drive oh_usage_enforce once against the stubbed report, in a subshell because
# its skip/fail paths exit. Captures stdout+stderr in $out and the code in $rc.
drive() {
  local stdout="$1" exit_code="$2" no_skip="${3:-}" stderr="${4:-codex: the app-server went away}"
  set +e
  out="$(
    FAKE_STDOUT="$stdout" FAKE_EXIT="$exit_code" \
      FAKE_STDERR="$stderr" \
      ONEHARNESS_BIN="$tmp/oneharness" OH_E2E_NO_SKIP="$no_skip" \
      bash -c "set -euo pipefail; source '$root/scripts/e2e-lib.sh'; oh_usage_enforce codex" 2>&1
  )"
  rc=$?
  set -e
}

# An identity report. Cases about availability pass a valid reported zero for
# the reset credits, so only the branch under test can fail them.
no_credits='{"state":"reported","available_count":0,"credits":[]}'
identity() {
  printf '{"schema_version":"0.1","identities":[{"harness":"codex","availability":%s,"reset_credits":%s}]}' \
    "$1" "${2:-$no_credits}"
}

# 1. Absent: nothing to probe, so the phase steps aside rather than reporting
#    drift — the developer-box stance the library documents.
drive "$(identity '{"state":"unknown","reason":{"kind":"binary_missing","bin":"codex"}}')" 0
[ "$rc" -eq 0 ] || fail "an absent harness must exit 0, got $rc: $out"
case "$out" in
  *"SKIP:"*"not installed"*"nothing to probe"*) ;;
  *) fail "an absent harness must skip with a stated reason, got: $out" ;;
esac

# 2. Installed but silent: exactly the drift this phase exists to catch. It must
#    stay a hard failure, and say what to do about it.
drive "$(identity '{"state":"unknown","reason":{"kind":"probe_failed","message":"no answer"}}')" 0
[ "$rc" -eq 1 ] || fail "an unanswered probe must fail, got exit $rc: $out"
case "$out" in
  *"Next, in order:"*"HoldUntilAnswered"*"FAIL:"*"no answer out of the harness"*) ;;
  *) fail "an unanswered probe must fail with its next actions, got: $out" ;;
esac

# 3. The same absence, in CI. Every e2e workflow installs its harness up front,
#    so a skip there means install/detection broke and the job would go green
#    having probed nothing.
drive "$(identity '{"state":"unknown","reason":{"kind":"binary_missing","bin":"codex"}}')" 0 1
[ "$rc" -eq 1 ] || fail "OH_E2E_NO_SKIP must turn the absence into a failure, got exit $rc: $out"

# 4. No report at all: the helper cannot read a state, so it reports the exit
#    code and what to do next rather than only the symptom.
drive "" 2
[ "$rc" -eq 1 ] || fail "an empty report must fail, got exit $rc: $out"
case "$out" in
  *"exited 2"*"Next, in order:"*"usage/config error"*"FAIL:"*"produced no report"*) ;;
  *) fail "an empty report must name the exit code and a next action, got: $out" ;;
esac

# 4b. A probe that answered, but whose shared model catalog refresh failed
#     against the harness: the phase is codex's drift gate for the cache that
#     refresh reads, so it fails and says where the reader lives.
drive "$(identity '{"state":"unavailable","reason":"api_key_auth"}')" 0 "" \
  "oneharness: warning: codex usage probe: the shared Codex model catalog could not be refreshed (Codex wrote no fresh catalog within 10 s)"
[ "$rc" -eq 1 ] || fail "a failed catalog refresh must fail the phase, got exit $rc: $out"
case "$out" in
  *"within 10 s"*"Next, in order:"*"read_codex_cache"*"FAIL:"*"shared model catalog refresh failed"*) ;;
  *) fail "a failed catalog refresh must quote the warning and name the reader, got: $out" ;;
esac

# 5. An answer — either flavour, since CI's API-key identity honestly reports
#    `unavailable` while a subscription box reports windows — passes and logs the
#    reading, which is the phase's only evidence that it ran.
drive "$(identity '{"state":"unavailable","reason":"api_key_auth"}')" 0
[ "$rc" -eq 0 ] || fail "an answered probe must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"unavailable (api_key_auth)"*) ;;
  *) fail "an answered probe must log the reading it got, got: $out" ;;
esac

drive "$(identity '{"state":"available","windows":[{"id":"codex","usage":{"used_percent":31}}]}')" 0
[ "$rc" -eq 0 ] || fail "a reported headroom must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"headroom codex 31"*) ;;
  *) fail "a reported headroom must be logged, got: $out" ;;
esac

# 5b. The reset credits are logged beside the reading, and a report whose
#     identity lacks them, or whose summary did not parse, fails: absent is a
#     report this phase cannot trust, and `unreadable` is the summary drifting.
headroom='{"state":"available","windows":[{"id":"codex","usage":{"used_percent":31}}]}'
row='{"id":"a","status":"available","reset_type":"codexRateLimits","granted_at":"2026-09-01T00:00:00Z"}'
drive "$(identity "$headroom" "{\"state\":\"reported\",\"available_count\":3,\"credits\":[$row]}")" 0
[ "$rc" -eq 0 ] || fail "reported credits must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"reset credits reported 3 (1 listed)"*) ;;
  *) fail "reported credits must be logged with their count, got: $out" ;;
esac

drive "$(identity '{"state":"unavailable","reason":"api_key_auth"}' '{"state":"unknown","reason":{"kind":"no_answer"}}')" 0
[ "$rc" -eq 0 ] || fail "credits with no answer to read must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"reset credits unknown no_answer"*) ;;
  *) fail "an unknown credits reason must be logged, got: $out" ;;
esac

drive "$(identity "$headroom" '{"state":"unknown","reason":{"kind":"unreadable","message":"no availableCount"}}')" 0
[ "$rc" -eq 1 ] || fail "an unreadable credits summary must fail, got exit $rc: $out"
case "$out" in
  *"Next, in order:"*"FAIL:"*"reset_credits=unknown unreadable: no availableCount"*) ;;
  *) fail "an unreadable credits summary must fail with its message, got: $out" ;;
esac

drive "$(identity "$headroom" '{"state":"reported","available_count":18446744073709551615}')" 0
[ "$rc" -eq 0 ] || fail "the largest u64 count must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"reset credits reported 18446744073709551615 (count only)"*) ;;
  *) fail "the largest u64 count must be logged exactly, got: $out" ;;
esac

drive "$(identity "$headroom" '{"state":"reported","available_count":2}')" 0
[ "$rc" -eq 0 ] || fail "a count-only summary must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"reset credits reported 2 (count only)"*) ;;
  *) fail "a count-only summary must be logged as one, got: $out" ;;
esac

# The report is external input: a summary off the contract is refused with the
# field jq found wrong, never logged as a reading.
for malformed in \
  '{"state":"reported"}|available_count is null' \
  '{"state":"reported","available_count":-1}|available_count is -1' \
  '{"state":"reported","available_count":1.5}|available_count is 1.5' \
  '{"state":"reported","available_count":1,"credits":{}}|credits is object' \
  '{"state":"unknown"}|reason is null' \
  '{"state":"unknown","reason":{"kind":"zero"}}|kind "zero" is not one' \
  '{"state":"unknown","reason":{"kind":"unreadable","message":7}}|message is number' \
  '{"state":"spent"}|state "spent" is not one' \
  '[]|reset_credits is array' \
  '{"state":"reported","available_count":18446744073709551616}|not a u64' \
  '{"state":"reported","available_count":9007199254740992.5}|not a u64' \
  '{"state":"reported","available_count":1e3}|not a u64' \
  '{"state":"reported","available_count":1,"credits":[7]}|credits[0] is number' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a"}]}|credits[0] has no status' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":1}]}|credits[0].granted_at is number' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":"2026-09-01T00:00:00Z","title":2}]}|credits[0].title is number' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":"2026-09-01T00:00:00Z","owner":"b"}]}|credits[0] carries unknown field(s): owner' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":"garbage"}]}|credits[0].granted_at is "garbage", not a UTC instant' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":"2026-09-01T00:00:00Z","expires_at":"2026-13-01T00:00:00Z"}]}|credits[0].expires_at is "2026-13-01T00:00:00Z", not a UTC instant' \
  '{"state":"reported","available_count":1,"credits":[{"id":"a","status":"available","reset_type":"x","granted_at":"2026-09-01T00:00:00+00:00"}]}|credits[0].granted_at is "2026-09-01T00:00:00+00:00", not a UTC instant'; do
  drive "$(identity "$headroom" "${malformed%%|*}")" 0
  [ "$rc" -eq 1 ] || fail "${malformed%%|*} must fail, got exit $rc: $out"
  case "$out" in
    *"FAIL:"*"reset_credits=<malformed> "*"${malformed#*|}"*) ;;
    *) fail "${malformed%%|*} must fail naming '${malformed#*|}', got: $out" ;;
  esac
done

drive "$(printf '{"schema_version":"0.1","identities":[{"harness":"codex","availability":%s}]}' "$headroom")" 0
[ "$rc" -eq 1 ] || fail "an identity without reset_credits must fail, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"reset_credits=<absent>"*) ;;
  *) fail "an identity without reset_credits must say so, got: $out" ;;
esac

# 5c. A credit's timestamps are held to what the Rust parser accepts, through
#     the matrix its own test reads: every canonical instant passes and every
#     invalid one — an impossible date included — is refused. jq on Windows
#     ends each raw line with CRLF, so the `\r` is dropped before an instant is
#     spliced into JSON, where it would be an unescaped control character.
matrix="$root/tests/fixtures/utc-instant-matrix.json"
for kind in canonical invalid; do
  instants="$(jq -er --arg kind "$kind" '.[$kind][]' "$matrix" | tr -d '\r')" || fail "could not read .$kind from $matrix"
  while IFS= read -r instant; do
    drive "$(identity "$headroom" "{\"state\":\"reported\",\"available_count\":1,\"credits\":[{\"id\":\"a\",\"status\":\"available\",\"reset_type\":\"x\",\"granted_at\":\"2026-09-01T00:00:00Z\",\"expires_at\":\"$instant\"}]}")" 0
    case "$kind:$rc" in
      canonical:0 | invalid:1) ;;
      canonical:*) fail "the canonical instant $instant must pass, got exit $rc: $out" ;;
      invalid:*) fail "the invalid instant $instant must be refused, got exit $rc: $out" ;;
    esac
  done <<<"$instants"
done

# 5d. A Windows jq ends its lines CRLF, and command substitution removes only
#     trailing newlines, so a carriage return kept from jq's output would turn
#     `<absent>` into a different word and land inside the logged line. This
#     stand-in jq ends every line CRLF, so the helper is held to dropping it on
#     every platform rather than only on the Windows runner.
real_jq="$(command -v jq)"
{ mkdir "$tmp/crlf" && cat >"$tmp/crlf/jq" <<SHIM && chmod +x "$tmp/crlf/jq"; } ||
#!/usr/bin/env bash
set -euo pipefail
"$real_jq" "\$@" | awk '{ printf "%s\\r\\n", \$0 }'
SHIM
  fail "could not write the CRLF jq stand-in under $tmp/crlf — check that the host temp dir is writable (df -h \"$tmp\")"
PATH="$tmp/crlf:$PATH" drive "$(identity "$headroom" "{\"state\":\"reported\",\"available_count\":3,\"credits\":[$row]}")" 0
[ "$rc" -eq 0 ] || fail "reported credits under a CRLF jq must pass, got exit $rc: $out"
case "$out" in
  *$'\r'*) fail "a carriage return from a CRLF jq reached the log (shown as \\r): ${out//$'\r'/\\r}" ;;
  *"PASS: codex answered its usage probe — headroom codex 31; reset credits reported 3 (1 listed)") ;;
  *) fail "reported credits under a CRLF jq must be logged whole, got: $out" ;;
esac
PATH="$tmp/crlf:$PATH" drive "$(printf '{"schema_version":"0.1","identities":[{"harness":"codex","availability":%s}]}' "$headroom")" 0
[ "$rc" -eq 1 ] || fail "an identity without reset_credits under a CRLF jq must fail, got exit $rc: $out"
case "$out" in
  *"Next, in order:"*"FAIL:"*"reset_credits=<absent>)"*) ;;
  *) fail "an identity without reset_credits under a CRLF jq must be named <absent>, got: $out" ;;
esac

# The sibling phase holds a different distinction: whether the probe's ANSWER
# still depends on the directory it was pointed at (#1279). Only a real Claude
# Code can exercise that live, so its branches are pinned here against a stubbed
# harness whose "session start" costs what the driver chooses.
#
# Those costs are charged to a clock file the phase reads in place of the wall
# clock: starting a process can take seconds on a loaded runner, which a real
# clock would report as the probe paying for the hook.
cat >"$tmp/charge" <<'CHARGE'
#!/usr/bin/env bash
set -euo pipefail
now="$(cat "$FAKE_CLOCK")"
printf '%s\n' "$((now + $1))" >"$FAKE_CLOCK"
CHARGE
chmod +x "$tmp/charge"

# The stub harness. With no cost to charge it takes no time, which is
# the platform-cannot-run-the-fixture case; with one it stands in for a project
# whose session-start work costs that long.
cat >"$tmp/claude" <<'HARNESS'
#!/usr/bin/env bash
[ -n "${FAKE_HOOK_COST:-}" ] && "$FAKE_CHARGE" "$FAKE_HOOK_COST"
if [ -n "${FAKE_HARNESS_ERROR:-}" ]; then
    printf '%s\n' "$FAKE_HARNESS_ERROR" >&2
    exit 2
fi
exit 0
HARNESS
chmod +x "$tmp/claude"

# The stub `oneharness`, which answers both verbs this phase drives: `detect`
# names the harness binary above, and `usage` returns a chosen report — after
# charging the clock, when the probe is being made to pay the hook's cost.
cat >"$tmp/oneharness-cwd" <<'STUB'
#!/usr/bin/env bash
case "$1" in
detect)
    if [ -n "${FAKE_HARNESS_BIN:-}" ]; then
        printf '{"detected":[{"id":"claude-code","available":true,"path":"%s"}]}\n' "$FAKE_HARNESS_BIN"
    else
        printf '{"detected":[{"id":"claude-code","available":false,"path":null}]}\n'
    fi
    ;;
usage)
    case " $* " in
    *"/hooked "*)
        [ -n "${FAKE_PROBE_COST:-}" ] && "$FAKE_CHARGE" "$FAKE_PROBE_COST"
        printf '%s\n' "${FAKE_HOOKED:-$FAKE_PLAIN}"
        ;;
    *) printf '%s\n' "$FAKE_PLAIN" ;;
    esac
    ;;
esac
exit 0
STUB
chmod +x "$tmp/oneharness-cwd"

# Drive oh_usage_cwd_enforce once, under a throwaway HOME so the workspace-trust
# preparation it runs cannot touch the developer's own ~/.claude.json.
drive_cwd() {
  local harness_bin="$1" hook_cost="$2" probe_cost="$3" hooked="$4" plain="$5"
  local id="${6:-claude-code}"
  local home
  home="$(mktemp -d)"
  echo 0 >"$tmp/clock"
  set +e
  out="$(
    FAKE_CLOCK="$tmp/clock" FAKE_CHARGE="$tmp/charge" \
      FAKE_HARNESS_BIN="$harness_bin" FAKE_HOOK_COST="$hook_cost" \
      FAKE_HARNESS_ERROR="${FAKE_HARNESS_ERROR:-}" \
      FAKE_PROBE_COST="$probe_cost" FAKE_HOOKED="$hooked" FAKE_PLAIN="$plain" \
      HOME="$home" ONEHARNESS_BIN="$tmp/oneharness-cwd" \
      bash -c "set -euo pipefail; source '$root/scripts/e2e-lib.sh'
                     OH_USAGE_HOOK_MARGIN=1
                     _oh_usage_now() { cat \"\$FAKE_CLOCK\"; }
                     oh_usage_cwd_enforce $id" 2>&1
  )"
  rc=$?
  set -e
  rm -rf "$home"
}

reading() {
  printf '{"identities":[{"harness":"claude-code","plan":"%s","auth_mode":"subscription","selector":{"kind":"env_path","env":"CLAUDE_CONFIG_DIR","path":"/h/.claude"},"availability":{"state":"available","windows":[{"id":"five_hour"}]}}]}' "$1"
}

# The clock the live phase really runs on, which every case below replaces: it
# must advance, or no probe there could ever be found waiting.
elapsed="$(bash -c "set -euo pipefail; source '$root/scripts/e2e-lib.sh'
                    t0=\"\$(_oh_usage_now)\"; sleep 1; echo \$((\$(_oh_usage_now) - t0))")"
[ "$elapsed" -ge 1 ] || fail "the phase's own clock read ${elapsed}s across a 1s sleep, so it cannot time a probe"

# 6. Absent harness: nothing to point at a directory, so the phase steps aside.
drive_cwd "" "" "" "$(reading max)" "$(reading max)"
[ "$rc" -eq 0 ] || fail "an absent harness must exit 0 for the cwd phase, got $rc: $out"
case "$out" in
  *"SKIP:"*"not installed"*"nothing to probe"*) ;;
  *) fail "an absent harness must skip with a stated reason, got: $out" ;;
esac

# 7. A fixture that costs nothing: the platform could not run the hook command,
#    so there is no working-directory dependence to be free of and a PASS here
#    would be a pass nobody established.
drive_cwd "$tmp/claude" "" "" "$(reading max)" "$(reading max)"
[ "$rc" -eq 0 ] || fail "an unfired fixture must exit 0, got $rc: $out"
case "$out" in
  *"SKIP:"*"did not cost anything here"*) ;;
  *) fail "an unfired fixture must skip naming what did not happen, got: $out" ;;
esac

# 7b. A control that would not open a session at all establishes nothing about
#     the fixture, so it skips carrying the CLI's own words rather than blaming
#     the platform for a sleep it never got to.
FAKE_HARNESS_ERROR="Error: this workspace has not been trusted" \
  drive_cwd "$tmp/claude" "" "" "$(reading max)" "$(reading max)"
[ "$rc" -eq 0 ] || fail "a refused control must exit 0, got $rc: $out"
case "$out" in
  *"SKIP:"*"would not open a zero-turn session"*"has not been trusted"*) ;;
  *) fail "a refused control must skip in the CLI's own words, got: $out" ;;
esac

# 8. The regression itself: the probe pays the directory's session-start cost.
#    This is the whole reason the phase exists, so it must be a hard failure that
#    names the issue and says what to check.
drive_cwd "$tmp/claude" 4 4 "$(reading max)" "$(reading max)"
[ "$rc" -eq 1 ] || fail "a probe that waited out the hook must fail, got exit $rc: $out"
case "$out" in
  *"Next, in order:"*"setting-sources"*"FAIL:"*"depends on its working directory"*) ;;
  *) fail "the regression must fail with its next actions, got: $out" ;;
esac

# 8b. A probe paying part of the cost is short of that regression and still
#     dearer than where nothing is registered, so it fails on its own terms.
drive_cwd "$tmp/claude" 4 2 "$(reading max)" "$(reading max)"
[ "$rc" -eq 1 ] || fail "a probe that paid part of the hook must fail, got exit $rc: $out"
case "$out" in
  *"short of the whole"*"FAIL:"*"must be about the same"*) ;;
  *) fail "a partly paid hook must fail with its next actions, got: $out" ;;
esac

# 9. The fix in place: the probe answers without paying, and answers the same
#    thing it answers where nothing is registered.
drive_cwd "$tmp/claude" 4 "" "$(reading max)" "$(reading max)"
[ "$rc" -eq 0 ] || fail "an independent probe must pass, got exit $rc: $out"
case "$out" in
  *"PASS:"*"independent of its working directory"*) ;;
  *) fail "an independent probe must log its readings, got: $out" ;;
esac

# 10. Fast but different: dropping the directory's settings must change what the
#     probe WAITS ON, never what it reports. A phase that only timed the probe
#     would go green on a flag that silently changed the answer.
drive_cwd "$tmp/claude" 4 "" "$(reading pro)" "$(reading max)"
[ "$rc" -eq 1 ] || fail "a changed reading must fail even when fast, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"different identity from the hooked directory"*) ;;
  *) fail "a changed reading must say what differed, got: $out" ;;
esac

# 10b. The reset credits are part of the attribution too: two readings that
#      differ only in a valid summary are not the same identity.
credited() {
  printf '{"identities":[{"harness":"claude-code","plan":"max","auth_mode":"subscription","selector":{"kind":"env_path","env":"CLAUDE_CONFIG_DIR","path":"/h/.claude"},"availability":{"state":"available","windows":[{"id":"five_hour"}]},"reset_credits":%s}]}' "$1"
}
drive_cwd "$tmp/claude" 4 "" \
  "$(credited '{"state":"reported","available_count":1}')" \
  "$(credited '{"state":"unknown","reason":{"kind":"no_reader"}}')"
[ "$rc" -eq 1 ] || fail "readings differing only in reset credits must fail, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"different identity from the hooked directory"*) ;;
  *) fail "readings differing only in reset credits must say what differed, got: $out" ;;
esac

# 11. A probe that learned nothing has no duration to compare, so `unknown` is a
#     failure rather than a fast pass — the phase would otherwise read a probe
#     that asked and got no reply as one that answered without waiting.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","availability":{"state":"unknown","reason":{"kind":"probe_failed"}}}]}' \
  "$(reading max)"
[ "$rc" -eq 1 ] || fail "an unanswered probe must fail, got exit $rc: $out"
case "$out" in
  *"Next, in order:"*"FAIL:"*"got no answer out of the harness"*) ;;
  *) fail "an unanswered probe must fail with its next actions, got: $out" ;;
esac

# 12. The report is external input: a state the phase has never heard of, and a
#     report carrying no state at all, must be refused rather than measured as a
#     good answer that happened to arrive quickly.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","availability":{"state":"throttled"}}]}' \
  "$(reading max)"
[ "$rc" -eq 1 ] || fail "an unrecognized state must fail, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"cannot judge"*"state=throttled"*) ;;
  *) fail "an unrecognized state must name it, got: $out" ;;
esac

drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","availability":{}}]}' \
  "$(reading max)"
[ "$rc" -eq 1 ] || fail "a stateless report must fail, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"cannot judge"*"state=<absent>"*) ;;
  *) fail "a stateless report must say the field was absent, got: $out" ;;
esac

# 13. A report the probe accepted as an ANSWER can still be one the comparison
#     cannot judge. Two equally malformed reports produce two equal keys, so a
#     comparison that skipped validation would read that as proof.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","selector":{},"availability":{"state":"available","windows":[]}}]}' \
  '{"identities":[{"harness":"claude-code","selector":{},"availability":{"state":"available","windows":[]}}]}'
[ "$rc" -eq 1 ] || fail "a report missing a required identity field must fail, got exit $rc: $out"
case "$out" in
  *"identity has no auth_mode"*"FAIL:"*"not one this phase can compare"*) ;;
  *) fail "a missing required field must be named, got: $out" ;;
esac

# 14. And a field the key does not cover is refused rather than ignored: an
#     identity gaining one is a difference the comparison would otherwise call
#     "the same attribution".
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","tenant":"acme","availability":{"state":"available","windows":[]}}]}' \
  "$(reading max)"
[ "$rc" -eq 1 ] || fail "an unknown identity field must fail, got exit $rc: $out"
case "$out" in
  *"identity carries unknown field(s): tenant"*) ;;
  *) fail "an unknown identity field must be named, got: $out" ;;
esac

# 15. An OPTIONAL property is optional, not untyped: present but null, it would
#     otherwise join the key as the same empty value a second malformed report
#     contributes, and the two would compare equal.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","plan":null,"availability":{"state":"available","windows":[]}}]}' \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","plan":null,"availability":{"state":"available","windows":[]}}]}'
[ "$rc" -eq 1 ] || fail "a present-but-null optional field must fail, got exit $rc: $out"
case "$out" in
  *"plan is null, not string"*) ;;
  *) fail "a mistyped optional field must name its type, got: $out" ;;
esac

# 16. The windows are reduced into the key, so a window that carries no id is a
#     window the comparison cannot tell from any other.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","availability":{"state":"available","windows":[{"usage":{}}]}}]}' \
  "$(reading max)"
[ "$rc" -eq 1 ] || fail "a window without an id must fail, got exit $rc: $out"
case "$out" in
  *"a window has no id"*) ;;
  *) fail "a window without an id must say so, got: $out" ;;
esac

# 16b. The reset credits join the key validated, so two equally malformed
#      summaries cannot compare equal.
drive_cwd "$tmp/claude" 4 "" \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","availability":{"state":"available","windows":[]},"reset_credits":{"state":"reported"}}]}' \
  '{"identities":[{"harness":"claude-code","selector":{},"auth_mode":"subscription","availability":{"state":"available","windows":[]},"reset_credits":{"state":"reported"}}]}'
[ "$rc" -eq 1 ] || fail "malformed reset credits must fail the key, got exit $rc: $out"
case "$out" in
  *"available_count is null"*"FAIL:"*"not one this phase can compare"*) ;;
  *) fail "malformed reset credits must be named, got: $out" ;;
esac

# 17. The phase's fixture and its control are the harness's OWN mechanisms, so a
#     harness it has no arms for is a loud usage error — never a run that reports
#     a probe independent of a cost nothing registered. It refuses before any
#     scratch space exists, so the refusal leaks nothing either.
drive_cwd "$tmp/claude" 4 "" "$(reading max)" "$(reading max)" codex
[ "$rc" -eq 1 ] || fail "an unsupported harness must fail, got exit $rc: $out"
case "$out" in
  *"FAIL:"*"no session-start fixture or zero-turn control for codex"*) ;;
  *) fail "an unsupported harness must name what it lacks, got: $out" ;;
esac

# The usage output contract, held against the one place it is defined.
#
# oh_usage_cwd_enforce decides two things from it in shell: which availability
# states mean the harness ANSWERED, and which identity properties make up "the
# same attribution". Both are restatements of Rust and can fall behind it. The
# generated `usage_report` schema is that Rust's derived form — `sdk-check`
# refuses any drift between the two — so holding the shell against the schema is
# holding it against `UsageAvailability` and `UsageIdentity` themselves.
#
# The lists are read out of the helper rather than retyped here: a gate that
# restated them would be a third copy, and would pass while the helper drifted.
schema="$root/npm/oneharness-sdk/src/generated/schemas.json"
declared="$(bash -c "set -euo pipefail; source '$root/scripts/e2e-lib.sh' || exit 1
    printf '%s\n' \"\$OH_USAGE_ANSWERED_STATES \$OH_USAGE_SILENT_STATES\"
    printf '%s\n' \"\${OH_USAGE_IDENTITY_FIELDS[*]}\"
    printf '%s\n' \"\$OH_USAGE_CREDITS_UNKNOWN_KINDS\"
    printf '%s\n' \"\$OH_USAGE_CREDIT_REQUIRED_FIELDS\"
    printf '%s\n' \"\$OH_USAGE_CREDIT_REQUIRED_FIELDS \$OH_USAGE_CREDIT_OPTIONAL_FIELDS\"
    printf '%s\n' \"\$OH_USAGE_CREDIT_INSTANT_FIELDS\"
    printf '%s\n' \"\$OH_USAGE_CREDITS_JQ\"")" ||
  fail "scripts/e2e-lib.sh did not source cleanly, so its usage lists could not be read"
# Line $1 of the helper's declarations, as a sorted space-joined set. The
# Windows runner's `sort` ends its lines CRLF, so the `\r` is dropped before
# the join.
declared_set() { printf '%s' "$declared" | sed -n "$1p" | tr ' ' '\n' | sort | tr -d '\r' | tr '\n' ' '; }

# Every jq read of the generated schema below is guarded, so a read that fails
# names the file rather than letting a comparison pass on an empty answer.
unreadable_schema() { fail "could not read $1 from $schema — regenerate it with 'just sdk-generate'"; }
# One read of the generated schema, its carriage returns dropped: a Windows jq
# ends each line CRLF and command substitution removes only trailing newlines,
# so every line, the last included, would keep its `\r` into the comparison.
schema_read() {
  local out
  out="$(jq -er "$1" "$schema")" || return 1
  printf '%s' "${out//$'\r'/}"
}

# The drift comparisons, run once with the host's jq and once with one whose
# lines end CRLF as a Windows jq's do, so a schema read that kept its `\r`
# would fail here on every platform rather than only on the Windows runner.
# shellcheck disable=SC2016 # Every schema_read argument is a jq program, whose `$defs` and `$d` are jq names that must reach jq unexpanded; shellcheck exempts them only when the command is named jq.
schema_drift() {
  schema_states="$(schema_read '[.usage_report."$defs".UsageAvailability.oneOf[].properties.state.const]
                                | sort | join(" ") + " "')" ||
    unreadable_schema schema_states
  [ "$(declared_set 1)" = "$schema_states" ] || fail "oh_usage_cwd_enforce classifies the availability states [$(declared_set 1)] but UsageAvailability declares [$schema_states] — put each new state in OH_USAGE_ANSWERED_STATES or OH_USAGE_SILENT_STATES (scripts/e2e-lib.sh)"

  schema_fields="$(schema_read '[.usage_report."$defs".UsageIdentity.properties | keys[]]
                                | sort | join(" ") + " "')" ||
    unreadable_schema schema_fields
  [ "$(declared_set 2)" = "$schema_fields" ] || fail "the identity equivalence key covers [$(declared_set 2)] but UsageIdentity declares [$schema_fields] — a property outside the key is a difference the phase would call 'the same attribution' (scripts/e2e-lib.sh)"

  schema_kinds="$(schema_read '[.usage_report."$defs".ResetCreditsUnknown.oneOf[].properties.kind.const]
                               | sort | join(" ") + " "')" ||
    unreadable_schema schema_kinds
  [ "$(declared_set 3)" = "$schema_kinds" ] || fail "oh_usage_enforce recognizes the reset-credit unknown kinds [$(declared_set 3)] but ResetCreditsUnknown declares [$schema_kinds] — update OH_USAGE_CREDITS_UNKNOWN_KINDS (scripts/e2e-lib.sh)"

  schema_required="$(schema_read '.usage_report."$defs".ResetCredit.required | sort | join(" ") + " "')" ||
    unreadable_schema schema_required
  [ "$(declared_set 4)" = "$schema_required" ] || fail "oh_usage_enforce requires the credit fields [$(declared_set 4)] but ResetCredit requires [$schema_required] — update OH_USAGE_CREDIT_REQUIRED_FIELDS (scripts/e2e-lib.sh)"

  schema_row="$(schema_read '.usage_report."$defs".ResetCredit.properties | keys | join(" ") + " "')" ||
    unreadable_schema schema_row
  [ "$(declared_set 5)" = "$schema_row" ] || fail "oh_usage_enforce knows the credit fields [$(declared_set 5)] but ResetCredit declares [$schema_row] — update OH_USAGE_CREDIT_OPTIONAL_FIELDS (scripts/e2e-lib.sh)"

  # credits_line holds every row field to a string, and the count to a u64.
  not_strings="$(schema_read '.usage_report."$defs" as $d
      | [$d.ResetCredit.properties | to_entries[]
         | select([.value | .. | objects | select(has("type") or has("$ref"))
                   | if has("$ref") then $d[.["$ref"] | ltrimstr("#/$defs/")].type else .type end
                   | if type == "array" then .[] else . end
                   | select(. != "string" and . != "null")] | length > 0)
         | .key] | join(" ") + " "')" ||
    unreadable_schema not_strings
  [ "$not_strings" = " " ] || fail "ResetCredit declares non-string field(s) [$not_strings] but credits_line holds every row field to a string (scripts/e2e-lib.sh)"
  schema_instants="$(schema_read '.usage_report."$defs".ResetCredit.properties | to_entries
      | map(select([.value | .. | objects | .["$ref"]? | select(. == "#/$defs/UtcInstant")] | length > 0)
            | .key) | sort | join(" ") + " "')" ||
    unreadable_schema schema_instants
  [ "$(declared_set 6)" = "$schema_instants" ] || fail "oh_usage_enforce holds [$(declared_set 6)] to UTC instants but ResetCredit's UtcInstant fields are [$schema_instants] — update OH_USAGE_CREDIT_INSTANT_FIELDS (scripts/e2e-lib.sh)"
  count="$(schema_read '.usage_report."$defs".ResetCredits.oneOf[]
      | select(.properties.state.const == "reported") | .properties.available_count
      | "\(.type) \(.format) \(.minimum)"')" ||
    unreadable_schema count
  [ "$count" = "integer uint64 0" ] || fail "ResetCredits.available_count is now [$count], not the u64 is_u64 validates (scripts/e2e-lib.sh)"

  # The states credits_line branches on are spelled in its jq source.
  credit_states="$(schema_read '.usage_report."$defs".ResetCredits.oneOf[].properties.state.const')" ||
    unreadable_schema credit_states
  while IFS= read -r state; do
    case "$declared" in
      *"\$c.state == \"$state\""*) ;;
      *) fail "ResetCredits declares the state '$state' but credits_line in OH_USAGE_CREDITS_JQ has no branch for it (scripts/e2e-lib.sh)" ;;
    esac
  done <<<"$credit_states"
}
schema_drift
PATH="$tmp/crlf:$PATH" schema_drift

echo "check-usage-enforce: ok"
