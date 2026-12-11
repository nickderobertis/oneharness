#!/usr/bin/env bash
# Live e2e: out-of-band turn control (`run --control` + `oneharness interrupt`).
#
# Drives a REAL harness through a turn that produces one file per step,
# interrupts it from a separate process mid-flight, and proves the file count is
# frozen for 15 seconds afterwards. The filesystem is the assertion on purpose:
# some harnesses report a normal `end_turn` after a real cancellation, so a
# check that trusted the harness's own stop reason would pass for the wrong
# reason.
#
# Then a named handle across two turns, which must either continue ONE
# conversation or refuse to — the half no mock can alarm, since the resume
# request is the real CLI's own protocol.
#
# Then the same turn again with `interrupt --input`, which must do BOTH halves:
# freeze the original work AND carry out the redirected work, on the same
# dispatch. An interrupt that stopped the turn and quietly dropped the message
# passes the first phase and fails this one.
#
# This is a per-FEATURE live suite (like `e2e-schema.sh`), deliberately separate
# from the per-harness `e2e-<id>.sh` scripts: each phase drives a real
# multi-step turn and then waits out a 15-second freeze window, which is far too
# slow to add to a suite that runs on every PR. Run it on demand
# (`just live-control`) and after any change to the control path.
#
# One phase per harness that DECLARES a control mechanism, read from
# `oneharness list` — so a newly declared harness is exercised here without
# editing this script, and a harness whose capability was never proven cannot
# quietly skip.
#
# Auth and model mirror the per-harness scripts. A missing CLI or auth is a
# SKIP, never a failure.
#
# llmlint: ignore-file[tool_output_is_signal] Every live e2e script in this repo
# announces its phases (see e2e-claude.sh, e2e-schema.sh): the transcript is what
# attributes a later failure — or a hang inside a 15s freeze window — to a phase
# in a CI log where nobody can attach a debugger. Silence here would make a
# timeout indistinguishable from a harness that never started.
set -euo pipefail
# shellcheck source=scripts/e2e-lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/e2e-lib.sh"

note "== oneharness live e2e: out-of-band turn control (--control / interrupt [--input]) =="
need jq
# Every harness launch below is measured into target/e2e-telemetry/network/control.jsonl.
# A shared app-server's launch gets no descendant grace: pooled-kill proves the
# pool itself stops a killed dispatch's commands, and the measurer reaping a
# command the server's stop left running would pass a pool that leaks them.
oh_telemetry_setup control --shared-server-grace 0

# Wall-clock, formatted. Every phase drives a real multi-step turn, waits out a
# 15s freeze window, and retries an inconclusive attempt up to three times, so
# what this suite costs in time is not something a reader can infer from the
# transcript — a phase that started retrying, or a newly proven harness, shows
# up here as minutes that were not there before. `$SECONDS` is the whole run;
# pass a difference for one phase.
elapsed() { printf '%dm%02ds' "$(($1 / 60))" "$(($1 % 60))"; }

case "$(uname -s 2>/dev/null || echo unknown)" in
  MINGW* | MSYS* | CYGWIN*)
    note "control sockets are unix-only; nothing to verify on Windows"
    exit 0
    ;;
esac

BIN="$(oh_bin)"
[ -n "$BIN" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

# The capability matrix is the script's input: every harness declaring a
# mechanism must prove it here. `default_bin` rides along so a phase that probes
# the CLI directly (copilot's, below) can only ever probe the binary oneharness
# would spawn.
mapfile -t CONTROLLABLE < <(ONEHARNESS_NO_CONFIG=1 "$BIN" list --compact |
  jq -r '.harnesses[] | select(.control != null) | [.id, .control, .default_bin] | @tsv')

if [ "${#CONTROLLABLE[@]}" -eq 0 ]; then
  fail "no harness declares a control mechanism, so this suite would prove nothing"
fi
note "harnesses declaring turn control: ${CONTROLLABLE[*]}"

# Auth is per harness here, so a missing credential must retire ONE phase, not
# the suite: `need_env` exits, which would leave every harness after the
# unauthenticated one silently unexercised — exactly the quiet skip the
# capability-driven loop above exists to prevent. This returns instead, and the
# suite reports at the end whether anything actually ran.
#
# Each phase also accepts a `<HARNESS>_E2E_AUTH` sentinel alongside the provider
# keys CI supplies. Several of these CLIs authenticate from their own on-disk
# credentials (`~/.claude/.credentials.json`, `~/.codex/auth.json`) with no key
# in the environment at all, so on a developer host the key check alone would
# retire a phase whose harness is in fact ready to run. The sentinel is how that
# host says so; its value is never read. Copilot needs no sentinel — its phase
# asks copilot itself instead (see below), which is what a sentinel only
# approximates.
have_env() {
  local label="$1"
  shift
  local v
  for v in "$@"; do
    [ -n "${!v:-}" ] && return 0
  done
  note "  SKIP $label: none of $* is set"
  return 1
}

# A controlled codex turn runs on the pooled app-server by default. Three
# phases prove what pooling must never cost, each failing the suite naming its
# phase and assertion:
#   pooled-env    two concurrent pooled dispatches each run one command printing
#                 a digest of its own per-dispatch variable, once both are
#                 running theirs: each sees its own and not the other's, both
#                 ran on one server, and no per-dispatch value reached any
#                 thread rollout under the home;
#   pooled-kill   a pooled dispatch killed while its turn runs a heartbeat: the
#                 heartbeat stops within DEAD_LEASE_SWEEP_INTERVAL (2 s) plus
#                 DEAD_LEASE_STOP_DEADLINE (5 s), while a second dispatch holds
#                 the same server's lease so only the pool's stop can end it
#                 (the pool's lease records must show both on one server);
#   pooled-reuse  (Linux) the sustained-reuse workload, then onebudgetspec's
#                 check of live/control/budgets.yaml's memory budget;
#   run-overlay   a controlled turn under a run-level allowlist: the granted
#                 executable runs, every refusal holds, its overlay home is
#                 the run's alone (live/control/run_allowlist_live.py
#                 --codex-path control, against a scripted model endpoint, so
#                 it needs no Codex login; Linux only, where the grant
#                 applies), then the budget workload
#                 and onebudgetspec's check of codex-run-overlay-added-seconds.
# OH_CONTROL_ONLY=run-overlay runs the run-overlay phase alone: it needs no
# Codex login, only the installed codex.
# OH_CONTROL_ONLY=pooled runs these alone (the gate's journeys drive them with
# the mock harness standing for codex).

# $1 as a single-quoted shell literal (any ' in it as '\''), so a path written
# into a dispatch's command is always a path and never shell syntax.
literal() { printf "'%s'" "${1//\'/\'\\\'\'}"; }

# Start one pooled codex dispatch in the background; its pid is in POOLED_PID.
# Its session store is "$POOLED_DIR/s", one letter so the control socket's path
# stays under macOS's 104-byte sun_path limit beneath its long temp dir.
#   $1 session, $2 its report file, $3 its working directory, $4 the command
#   the prompt asks it to run (also exported as OH_POOLED_COMMAND), and
#   optionally $5, a file created once the dispatch has ended, however it
#   ended; POOLED_PID is then the subshell that creates it, not oneharness.
_oh_pooled_start() {
  local session="$1" report="$2" cwd="$3" command="$4" ended="${5:-}"
  if ! { : >"$report" && : >"$report.err"; }; then
    fail "$session: cannot create its report files $report and $report.err; check that $POOLED_DIR is writable"
  fi
  local -a argv=(run --harness codex --control
    --session "$session" --session-dir "$POOLED_DIR/s" --cwd "$cwd" --mode bypass
    --timeout "${OH_TIMEOUT:-180}" --compact
    --prompt "Run this shell command exactly once, as written, then reply with the single word done: $command")
  if [ -z "$ended" ]; then
    OH_POOLED_COMMAND="$command" ONEHARNESS_NO_CONFIG=1 "$BIN" "${argv[@]}" >"$report" 2>"$report.err" &
  else
    {
      local s=0
      OH_POOLED_COMMAND="$command" ONEHARNESS_NO_CONFIG=1 "$BIN" "${argv[@]}" >"$report" 2>"$report.err" || s=$?
      if ! : >"$ended"; then
        echo "$session: ended, but cannot create $ended to say so; check that $POOLED_DIR is writable" >>"$report.err"
        s=1
      fi
      exit "$s"
    } &
  fi
  POOLED_PID=$!
}

oh_pooled_env() {
  _oh_phase pooled-env
  local a b report_a report_b value_a value_b digest_a digest_b out_a out_b pid_a pid_b home
  value_a="pooled-a-${RANDOM}${RANDOM}${RANDOM}"
  value_b="pooled-b-${RANDOM}${RANDOM}${RANDOM}"
  digest() { printf %s "$1" | cksum | cut -d' ' -f1; }
  digest_a="$(digest "$value_a")"
  digest_b="$(digest "$value_b")"
  # The command prints a digest of the variable, never the value, so the
  # command's own output — which Codex keeps in its rollout — cannot stand in
  # for a leak of the environment itself.
  # shellcheck disable=SC2016 # expanded by the dispatch's own shell, in its own environment
  local probe='printf "probe=%s\n" "$(printf %s "$OH_POOLED_PROBE" | cksum | cut -d" " -f1)"'
  # Both dispatches hold their leases at once only while both are running: one
  # started late (a loaded host starts one late) would otherwise find the
  # first's server already released, reclaimed after its linger, and run on a
  # server of its own. So each command marks its arrival and waits for the
  # other's before it probes: their order comes from those two events, so a
  # slow host only makes the phase slower. Nothing timed ends the wait: it
  # ends on the other's arrival, or once the other's dispatch has ended (each
  # dispatch's end creates one file, "ended") without its command arriving —
  # it failed to start, its turn failed, or it never ran the command. The
  # command then says rendezvous=missed and probes; the other's own failure
  # (its wait, or its own-variable check below) is what fails the phase.
  # The rendezvous is the same text in both commands — an arrival is a fresh
  # file in one shared directory, the meeting two of them — so a command run
  # as the other dispatch's (a server leaking A's environment into B's
  # command, where the mock's command is that environment's) still arrives,
  # and fails as the leak, not on the other's end.
  # The directory is written into each command, not passed in its
  # environment: the environment is what this phase checks, and one dispatch
  # seeing the other's must fail as that, not as a missed rendezvous.
  # An arrival it cannot write ends the command before its probe, saying so,
  # which the own-variable checks below then name with that output.
  # The path is written as a single-quoted shell literal (any ' in it as
  # '\''), so whatever TMPDIR holds is a path and never shell syntax; its
  # glob always matches the command's own arrival, so no shell's no-match
  # rule applies; the end is one fixed name, tested with -e, never a glob.
  local meet_dir="$POOLED_DIR/meet" ended="$POOLED_DIR/ended" meet end
  mkdir -p "$meet_dir" ||
    fail "pooled-env: cannot create the rendezvous directory $meet_dir; check that $POOLED_DIR is writable"
  rm -f "$ended" ||
    fail "pooled-env: cannot clear the dispatches' end marker $ended; check that $POOLED_DIR is writable"
  meet="$(literal "$meet_dir")"
  end="$(literal "$ended")"
  # shellcheck disable=SC2016 # $# is the dispatch's own shell's
  meet="$(printf 'mktemp %s/here.XXXXXX >/dev/null || { echo rendezvous=unwritable: cannot create an arrival in %s; exit 1; }; until set -- %s/*; [ "$#" -ge 2 ]; do if [ -e %s ]; then echo rendezvous=missed; break; fi; sleep 0.1; done; ' \
    "$meet" "$meet" "$meet" "$end")"
  report_a="$POOLED_DIR/env-a.json"
  report_b="$POOLED_DIR/env-b.json"
  mkdir -p "$POOLED_DIR/wa" "$POOLED_DIR/wb" ||
    fail "pooled-env: cannot create the dispatches' working directories under $POOLED_DIR; check that it is writable"
  OH_POOLED_PROBE="$value_a" _oh_pooled_start pooled-env-a "$report_a" "$POOLED_DIR/wa" "$meet$probe" "$ended"
  a=$POOLED_PID
  OH_POOLED_PROBE="$value_b" _oh_pooled_start pooled-env-b "$report_b" "$POOLED_DIR/wb" "$meet$probe" "$ended"
  b=$POOLED_PID
  wait "$a" || fail "pooled-env: dispatch A failed: $(cat "$report_a.err")"
  wait "$b" || fail "pooled-env: dispatch B failed: $(cat "$report_b.err")"
  local tool_output='[.results[0].events[]? | select(.kind == "tool_call") | .output // empty] | join("\n")'
  out_a="$(jq -r "$tool_output" "$report_a")" ||
    fail "pooled-env: dispatch A's report is not JSON (see $report_a and $report_a.err)"
  out_b="$(jq -r "$tool_output" "$report_b")" ||
    fail "pooled-env: dispatch B's report is not JSON (see $report_b and $report_b.err)"
  case "$out_a" in *"probe=$digest_b"*) fail "pooled-env: dispatch A's command saw dispatch B's OH_POOLED_PROBE" ;; esac
  case "$out_b" in *"probe=$digest_a"*) fail "pooled-env: dispatch B's command saw dispatch A's OH_POOLED_PROBE" ;; esac
  case "$out_a" in *"probe=$digest_a"*) ;; *) fail "pooled-env: dispatch A's command did not see its own OH_POOLED_PROBE (output: ${out_a:-none})" ;; esac
  case "$out_b" in *"probe=$digest_b"*) ;; *) fail "pooled-env: dispatch B's command did not see its own OH_POOLED_PROBE (output: ${out_b:-none})" ;; esac
  pid_a="$(jq -r '.control.app_server.pid // empty' "$report_a")" ||
    fail "pooled-env: cannot read the server pid from dispatch A's report $report_a"
  pid_b="$(jq -r '.control.app_server.pid // empty' "$report_b")" ||
    fail "pooled-env: cannot read the server pid from dispatch B's report $report_b"
  [ -n "$pid_a" ] && [ "$pid_a" = "$pid_b" ] ||
    fail "pooled-env: the two dispatches ran on two servers (${pid_a:-none} and ${pid_b:-none}), not one"
  home="${CODEX_HOME:-$HOME/.codex}"
  if [ -d "$home/sessions" ]; then
    local leaked status=0
    leaked="$(grep -rlF -e "$value_a" -e "$value_b" "$home/sessions")" || status=$?
    case "$status" in
      0) fail "pooled-env: a per-dispatch value reached a thread rollout under $home/sessions: $(printf '%s' "$leaked" | head -3 | tr '\n' ' ')" ;;
      1) ;;
      *) fail "pooled-env: cannot scan the rollouts under $home/sessions (grep exit $status); check their permissions, then rerun" ;;
    esac
  fi
  note "  ok: each pooled dispatch saw only its own variable, both on server $pid_a, none in a rollout"
}

# The pool entry directory holding a live lease of the dispatch whose pid is
# $1 — `<state>/oneharness/servers/<key>`, where each lease names its
# holder's pid (crates/oneharness-core/src/io/server_pool.rs) — or nothing.
# A lease released between the listing and its read is no holder; one that
# is still there and cannot be read fails the phase with jq's diagnostic.
_oh_pooled_entry_of() {
  local lease holder
  for lease in "${XDG_STATE_HOME:-$HOME/.local/state}"/oneharness/servers/*/leases/*; do
    [ -f "$lease" ] || continue
    case "$lease" in *.tmp) continue ;; esac
    if ! holder="$(jq -r '.pid // empty' "$lease" 2>&1)"; then
      [ -e "$lease" ] || continue
      fail "pooled-kill: cannot read the pool lease $lease: $holder"
    fi
    if [ "$holder" = "$1" ]; then
      printf '%s\n' "${lease%/leases/*}"
      return 0
    fi
  done
}

# The pid of the server a pool entry directory $1 names in its server.json,
# or nothing when $1 is empty (no entry was found). A record that cannot be
# read fails the phase with jq's diagnostic.
_oh_pooled_server_of() {
  local record
  [ -n "$1" ] || return 0
  record="$(jq -r '.pid // empty' "$1/server.json" 2>&1)" ||
    fail "pooled-kill: cannot read the pool's server record $1/server.json: $record"
  printf '%s\n' "$record"
}

oh_pooled_kill() {
  _oh_phase pooled-kill
  # The bound is DEAD_LEASE_SWEEP_INTERVAL + DEAD_LEASE_STOP_DEADLINE, in
  # seconds (io/server_pool.rs); the journey
  # the_control_suite_s_kill_bound_is_the_pool_s_own_deadlines fails when the two
  # drift apart.
  local sweep_s=2 stop_s=5
  local beat="$POOLED_DIR/heartbeat" pid lines last killed_at limit settled stamp now bound=$((sweep_s + stop_s)) waited=0 quiet=0
  local held="$POOLED_DIR/held" release="$POOLED_DIR/release" hold
  mkdir -p "$POOLED_DIR/wk" "$POOLED_DIR/wh" ||
    fail "pooled-kill: cannot create the dispatches' working directories under $POOLED_DIR; check that it is writable"
  # A second dispatch holds the same server's lease until the verdict is in.
  # Left with no lease, the server lingers out and stops during the watch, and
  # whatever ends its process tree with it — the network recorder's measuring
  # namespace does, on every Linux leg with pasta — ends an escaped heartbeat
  # too, so a pool that never stopped it would pass. Held, the server outlives
  # the watch, and only the pool's stop of the killed dispatch's commands can
  # end the heartbeat. Its command ends on the release, or once this phase's
  # directory is gone (a failing suite removes it), never on a clock.
  _oh_pooled_start pooled-hold "$POOLED_DIR/hold.json" "$POOLED_DIR/wh" \
    "$(printf ': >%s || exit 1; until [ -e %s ] || [ ! -d %s ]; do sleep 0.2; done' \
      "$(literal "$held")" "$(literal "$release")" "$(literal "$POOLED_DIR/wh")")"
  hold=$POOLED_PID
  until [ -e "$held" ]; do
    sleep 0.2
    waited=$((waited + 1))
    [ "$waited" -lt 900 ] || fail "pooled-kill: the holding dispatch's command never started (see $POOLED_DIR/hold.json.err)"
    kill -0 "$hold" 2>/dev/null || fail "pooled-kill: the holding dispatch ended before its command started: $(cat "$POOLED_DIR/hold.json.err")"
  done
  waited=0
  # shellcheck disable=SC2016 # expanded by the dispatch's own shell, in its own environment
  OH_POOLED_BEAT="$beat" _oh_pooled_start pooled-kill "$POOLED_DIR/kill.json" "$POOLED_DIR/wk" \
    'while date +%s >>"$OH_POOLED_BEAT"; do sleep 0.1; done; echo "heartbeat: cannot append to $OH_POOLED_BEAT" >&2; exit 1'
  pid=$POOLED_PID
  # The heartbeat's line count: 0 until the command first writes it, and a
  # file that exists but cannot be read fails the phase naming it.
  beats() {
    [ -e "$beat" ] || {
      echo 0
      return 0
    }
    wc -l <"$beat" || fail "pooled-kill: cannot read the heartbeat file $beat"
  }
  while :; do
    lines="$(beats)" || exit 1
    [ "$lines" -lt 3 ] || break
    sleep 0.2
    waited=$((waited + 1))
    [ "$waited" -lt 900 ] || {
      # Already ended or not, the phase fails here naming why.
      kill -9 "$pid" 2>/dev/null || note "  the dispatch (pid $pid) had already ended"
      fail "pooled-kill: the heartbeat never started (see $POOLED_DIR/kill.json.err)"
    }
    kill -0 "$pid" 2>/dev/null || fail "pooled-kill: the dispatch ended before its heartbeat started: $(cat "$POOLED_DIR/kill.json.err")"
  done
  # The hold proves nothing unless both dispatches lease ONE server: on two,
  # the killed one's server lingers out during the watch, and whatever ends
  # its tree could end the heartbeat in the pool's place. Read from the
  # pool's own records while both run: the entry holding each dispatch's
  # lease, and the server that entry names.
  local entry_hold entry_kill server_hold server_kill
  entry_hold="$(_oh_pooled_entry_of "$hold")" || {
    kill -9 "$pid" 2>/dev/null || true
    fail "pooled-kill: cannot read the holding dispatch's pool lease (see the diagnostic above)"
  }
  entry_kill="$(_oh_pooled_entry_of "$pid")" || {
    kill -9 "$pid" 2>/dev/null || true
    fail "pooled-kill: cannot read the killed dispatch's pool lease (see the diagnostic above)"
  }
  server_hold="$(_oh_pooled_server_of "$entry_hold")" || {
    kill -9 "$pid" 2>/dev/null || true
    fail "pooled-kill: cannot read the holding dispatch's server record (see the diagnostic above)"
  }
  server_kill="$(_oh_pooled_server_of "$entry_kill")" || {
    kill -9 "$pid" 2>/dev/null || true
    fail "pooled-kill: cannot read the killed dispatch's server record (see the diagnostic above)"
  }
  if [ -z "$entry_hold" ] || [ -z "$entry_kill" ] || [ "$entry_hold" != "$entry_kill" ] ||
    [ -z "$server_kill" ] || [ "$server_hold" != "$server_kill" ]; then
    kill -9 "$pid" 2>/dev/null || true
    fail "pooled-kill: the holding dispatch (pid $hold, pool entry ${entry_hold:-none}, server ${server_hold:-none}) and the killed one (pid $pid, pool entry ${entry_kill:-none}, server ${server_kill:-none}) do not lease one server, so the watch could credit that server's end with the pool's stop"
  fi
  if ! kill -9 "$pid" 2>/dev/null; then
    kill -0 "$pid" 2>/dev/null &&
      fail "pooled-kill: cannot SIGKILL the dispatch (pid $pid), which is still running; check that this shell owns it"
    fail "pooled-kill: the dispatch (pid $pid) ended before it could be killed: $(cat "$POOLED_DIR/kill.json.err")"
  fi
  # The kill's own second, read once it has landed: each heartbeat line is the
  # epoch second it was written, so the verdict reads the heartbeat's clock and
  # not this loop's pace, which a loaded host slows.
  killed_at="$(date +%s)" || fail "pooled-kill: cannot read the clock after the kill"
  wait "$pid" 2>/dev/null || true
  # A line stamped past the bound (and a second's grace for whole-second
  # stamps) fails the phase. A heartbeat that goes still is watched on until
  # the wall clock is past the bound by a margin and it has been still for 1 s:
  # one starved of the CPU for a second stalls without stopping, and only a
  # line written after the stall tells the two apart.
  limit=$((killed_at + bound + 1))
  settled=$((limit + 3))
  last="$(beats)" || exit 1
  waited=0
  while :; do
    sleep 0.2
    waited=$((waited + 1))
    # The last COMPLETE line, read by its number: `wc -l` counts only lines
    # whose newline has landed, and the file is only appended to, so that line
    # is whole and stays put while the heartbeat writes on. `tail -n 1` read
    # the file's end mid-append instead, and on macOS it once returned two
    # beats as one line.
    lines="$(beats)" || exit 1
    stamp="$(sed -n "$((lines))p" "$beat")" || fail "pooled-kill: cannot read the heartbeat file $beat"
    [[ "$stamp" =~ ^[0-9]+$ ]] ||
      fail "pooled-kill: the heartbeat's last line is not an epoch second: '$stamp' in $beat"
    [ "$stamp" -le "$limit" ] ||
      fail "pooled-kill: the killed dispatch's heartbeat kept beating $((stamp - killed_at)) s after the kill, past DEAD_LEASE_SWEEP_INTERVAL + DEAD_LEASE_STOP_DEADLINE (${bound} s)"
    if [ "$lines" != "$last" ]; then
      quiet=0
      last="$lines"
    else
      quiet=$((quiet + 1))
    fi
    now="$(date +%s)" || fail "pooled-kill: cannot read the clock while watching the heartbeat"
    [ "$now" -lt "$settled" ] || [ "$quiet" -lt 5 ] || break
    [ "$waited" -lt 300 ] ||
      fail "pooled-kill: the heartbeat was still not settled $((now - killed_at)) s after the kill (last line: $stamp)"
  done
  : >"$release" || fail "pooled-kill: cannot create $release to end the holding dispatch; check that $POOLED_DIR is writable"
  wait "$hold" || fail "pooled-kill: the holding dispatch failed: $(cat "$POOLED_DIR/hold.json.err")"
  note "  ok: the killed dispatch's heartbeat stopped $((stamp - killed_at)) s after the kill (bound ${bound} s)"
}

oh_pooled_reuse() {
  _oh_phase pooled-reuse
  case "$(uname -s)" in
    Linux*) ;;
    *)
      note "  SKIP pooled-reuse: the memory budget is measured on Linux only; not run on $(uname -s)"
      return 0
      ;;
  esac
  OH_REUSE_CODEX=codex bash "$OH_REPO_ROOT/live/control/app-server-reuse.sh" ||
    fail "pooled-reuse: the sustained-reuse workload failed; its error is above"
  # llmlint: ignore[work_goes_through_command_surface] The same frozen sync scripts/e2e-network-budget.sh runs before its onebudgetspec check, for the same reason: the live-control CI leg reaches this phase without `just bootstrap`, so it syncs the one locked workspace itself rather than through a recipe.
  uv sync --project "$OH_REPO_ROOT/python" --frozen --no-install-workspace --quiet ||
    fail "pooled-reuse: could not install onebudgetspec (uv sync); run 'just bootstrap', then rerun"
  (cd "$OH_REPO_ROOT/live/control" &&
    uv run --project "$OH_REPO_ROOT/python" --frozen --no-sync onebudgetspec check budgets.yaml \
      --id codex-shared-server-rss-growth) ||
    fail "pooled-reuse: the shared app-server memory budget (live/control/budgets.yaml) failed; its readings are above"
}

oh_run_overlay() {
  _oh_phase run-overlay
  case "$(uname -s)" in
    Linux*) ;;
    *)
      # This paid phase is Linux's. Windows withholds the run-level allowlist
      # (grant::platform_withheld_reason, proven by run_allowlist_platform.rs);
      # macOS applies it, proven against the real CLIs by the skill-isolation
      # target on check (macos-latest).
      note "  SKIP run-overlay: this paid phase runs on Linux only (the run-level allowlist is withheld on Windows and proven on macOS by the skill-isolation target); not run on $(uname -s)"
      return 0
      ;;
  esac
  # The real codex first on PATH, past the suite's measuring shim: the shim
  # runs each launch in its own network namespace, whose loopback is not the
  # scripted endpoint's, so codex never reached it ("Reconnecting... waiting
  # for network"). This phase's traffic is loopback alone, not the internet
  # spend the network budgets measure (as in oh_resume_stall_enforce).
  local codex path
  codex="$(_oh_unshimmed codex)" || codex="$(command -v codex)" ||
    fail "run-overlay: codex is not on PATH; install it (npm install -g @openai/codex)"
  path="$(dirname "$codex"):$PATH"
  # llmlint: ignore[e2e_not_mocked] The model is the one thing replaced: each CLI's permission check, sandbox and execution are the real installed codex, which is what this phase proves, and its acceptance bar names a scripted model endpoint in place of the paid provider (the spike-command-grant method), so a refusal settles by the decision Codex records rather than by a model's choice.
  PATH="$path" ONEHARNESS_BIN="$BIN" uv run --no-project --python ">=3.10" python "$OH_REPO_ROOT/live/control/run_allowlist_live.py" \
    --harness codex --codex-path control ||
    fail "run-overlay: a granted controlled Codex turn broke a guarantee; each failed check is above"
  # llmlint: ignore[e2e_not_mocked] The budget's stated workload is a scripted model endpoint answering each turn with one call of the granted command: what it times is what a grant adds around a turn, which a real model's own seconds, orders of magnitude longer and varying, would bury.
  PATH="$path" ONEHARNESS_BIN="$BIN" uv run --no-project --python ">=3.10" python "$OH_REPO_ROOT/live/control/run_allowlist_live.py" \
    --budget-telemetry "$OH_REPO_ROOT/target/e2e-telemetry/run-overlay/codex-turn.json" ||
    fail "run-overlay: the budget workload failed; its error is above"
  # llmlint: ignore[work_goes_through_command_surface] The same frozen sync pooled-reuse runs before its onebudgetspec check, for the same reason: the live-control CI leg reaches this phase without `just bootstrap`.
  uv sync --project "$OH_REPO_ROOT/python" --frozen --no-install-workspace --quiet ||
    fail "run-overlay: could not install onebudgetspec (uv sync); run 'just bootstrap', then rerun"
  (cd "$OH_REPO_ROOT/live/control" &&
    uv run --project "$OH_REPO_ROOT/python" --frozen --no-sync onebudgetspec check budgets.yaml \
      --id codex-run-overlay-added-seconds) ||
    fail "run-overlay: the granted-turn budget (live/control/budgets.yaml) failed; its figures are above"
}

if [ "${OH_CONTROL_ONLY:-}" = run-overlay ]; then
  command -v codex >/dev/null 2>&1 || skip "run-overlay: no codex on PATH"
  note "» codex: run-overlay — a granted controlled turn runs its executable alone, on its own overlay home"
  oh_run_overlay
  note "OH_CONTROL_ONLY=run-overlay: the run-overlay phase ran; no other phase was run"
  exit 0
fi

if printf '%s\n' "${CONTROLLABLE[@]}" | grep -q '^codex'; then
  if have_env "Codex auth (shared app-server phases)" CODEX_E2E_AUTH OPENAI_API_KEY; then
    POOLED_DIR="$(oh_socket_sandbox)" || fail "cannot create a scratch directory for the shared app-server phases; check that the host temp dir is writable"
    trap 'rm -rf "$POOLED_DIR" || note "  could not remove $POOLED_DIR; delete it by hand"' EXIT
    export OH_MODEL="${CODEX_E2E_MODEL:-}"
    note "» codex: pooled-env — two pooled dispatches each see only their own environment, on one server"
    oh_pooled_env
    note "» codex: pooled-kill — a killed pooled dispatch's commands stop within the sweep plus the stop deadline"
    oh_pooled_kill
    note "» codex: pooled-reuse — a shared server serving sequential leases keeps no per-dispatch memory"
    oh_pooled_reuse
  fi
  # Not under OH_CONTROL_ONLY=pooled: the gate's journeys run that selection
  # with a harness double standing for codex, and this phase drives the real CLI.
  if [ "${OH_CONTROL_ONLY:-}" != pooled ] && command -v codex >/dev/null 2>&1; then
    note "» codex: run-overlay — a granted controlled turn runs its executable alone, on its own overlay home"
    oh_run_overlay
  fi
fi
if [ "${OH_CONTROL_ONLY:-}" = pooled ]; then
  oh_wait_pooled_servers
  note "OH_CONTROL_ONLY=pooled: the shared app-server phases ran; no per-harness phase was run"
  exit 0
fi

proven=()
skipped=()
failed=()
refused=()
gaps=()

# A phase this suite REPORTS rather than runs, with the concrete reason. A gap
# left in the verdict is a hole a reader can see; a phase quietly dropped is
# indistinguishable from coverage, and this feature has already lost a night to
# that difference.
#
# Empty for every (harness, phase) not named here, so a harness added later
# arrives with no gaps and has to earn its verdict.
#   $1 harness id, $2 phase key
known_gap() {
  case "$1:$2" in
    opencode:control-mode)
      printf '%s' "a controlled turn under \`--mode default\` does not end (status=timeout) — opencode failed this phase in four consecutive CI cycles, and the mode delivery it was added with was reverted rather than fixed a fifth time (see \`control_mode_parity\`'s known-gap cell). Its interrupt and redirection are still proven below"
      ;;
    *) printf '' ;;
  esac
}

for declaration in "${CONTROLLABLE[@]}"; do
  IFS=$'\t' read -r id mechanism default_bin <<<"$declaration"
  case "$id" in
    claude-code)
      have_env "Claude auth" CLAUDE_E2E_AUTH CLAUDE_CODE_OAUTH_TOKEN ANTHROPIC_API_KEY || {
        skipped+=("$id")
        continue
      }
      export OH_MODEL="${CLAUDE_E2E_MODEL:-haiku}"
      ;;
    codex)
      have_env "Codex auth" CODEX_E2E_AUTH OPENAI_API_KEY || {
        skipped+=("$id")
        continue
      }
      export OH_MODEL="${CODEX_E2E_MODEL:-}"
      ;;
    opencode)
      have_env "OpenCode auth" OPENCODE_E2E_AUTH ANTHROPIC_API_KEY || {
        skipped+=("$id")
        continue
      }
      # The same fully-qualified id `e2e-opencode.sh` pins, and pinned for a
      # sharper reason here: this phase ran with NO model at all, because a
      # controlled opencode turn dropped `--model` on the floor. It then ran on
      # whatever the pooled server chose by itself — live, a free model
      # answering `Provider request failed with HTTP 401` — which is what made
      # this the one harness needing all three attempts (22m39s on
      # 2026-08-10) or running out of them. The model now reaches the session
      # the turn opens, so this is an ordinary `OH_MODEL` again.
      export OH_MODEL="${OPENCODE_E2E_MODEL:-anthropic/claude-haiku-4-5}"
      ;;
    goose)
      # Goose reads its provider/model from the environment (no --model flag
      # is mapped for it), exactly as `e2e-goose.sh` does — and `goose acp`
      # resolves them the same way an ordinary `goose run` would, so a missing
      # GOOSE_PROVIDER fails `session/new` rather than the turn.
      #
      # The MODEL is load-bearing here in a way it is not in the other phases:
      # this one needs a turn still in flight when the interrupt lands, so the
      # agent has to spread its work over time. `gpt-4o-mini` does not — it
      # ignores "one file per tool call" and writes all 60 in a single batched
      # command (measured: zero files for 15s, then 60 at once, turn over), and
      # work that is atomic can never be caught mid-flight. `claude-haiku`
      # honors it (~1 file every 2s), so prefer Anthropic where its key is
      # present. Either way an explicit GOOSE_MODEL/GOOSE_E2E_MODEL still wins.
      if [ -n "${ANTHROPIC_API_KEY:-}" ]; then
        export GOOSE_PROVIDER="${GOOSE_PROVIDER:-anthropic}"
        export GOOSE_MODEL="${GOOSE_MODEL:-${GOOSE_E2E_MODEL:-claude-haiku-4-5-20251001}}"
      else
        export GOOSE_PROVIDER="${GOOSE_PROVIDER:-openai}"
        export GOOSE_MODEL="${GOOSE_MODEL:-${GOOSE_E2E_MODEL:-gpt-4o-mini}}"
      fi
      # `GOOSE_E2E_AUTH` is the same sentinel every other phase accepts, and
      # goose needs one for the same reason: several of its providers take no
      # key from the environment at all, so the key check alone retires a phase
      # on a host whose goose is in fact ready to run. A host saying so
      # supplies its own GOOSE_PROVIDER/GOOSE_MODEL, which the defaults above
      # already defer to.
      #
      # NOT every provider is a usable substrate for THIS suite, and the trap
      # is worth naming: goose's own `claude-code` provider authenticates from
      # the local Claude Code CLI (so it needs no key) but does NOT honor
      # `session/cancel` — the ACP session is cancelled while the provider's
      # own subprocess carries on, and the phase below fails on the freeze
      # assertion having proven nothing about the mechanism (measured twice on
      # one host: 5 step files became 16, then 20, in the 15s after a served
      # interrupt). The same `acp-cancel` code path passes on copilot. Pick a
      # provider goose talks to over the wire.
      have_env "Goose provider key" GOOSE_E2E_AUTH OPENAI_API_KEY ANTHROPIC_API_KEY GOOGLE_API_KEY || {
        skipped+=("$id")
        continue
      }
      export OH_MODEL=""
      ;;
    # Crush resolves its provider from the ambient environment, and an
    # ANTHROPIC_API_KEY reaching the pooled server is what picks one it can
    # actually call: without it a host carrying AWS selectors falls through to
    # Bedrock, where a role lacking `bedrock:InvokeModelWithResponseStream`
    # answers `403` and the turn does no work there is anything to freeze.
    crush)
      have_env "Crush auth" CRUSH_E2E_AUTH ANTHROPIC_API_KEY || {
        skipped+=("$id")
        continue
      }
      export OH_MODEL="${CRUSH_E2E_MODEL:-}"
      ;;
    # Copilot is the one phase that does NOT ask the environment. Its login is
    # stored by `copilot login` in the OS credential store, so a host with no
    # GH_TOKEN/GITHUB_TOKEN runs copilot perfectly well — and the token gate
    # this replaces retired the phase on exactly such a host, which is how
    # copilot's control path came to ship with no live alarm. `oh_copilot_login_ready`
    # asks copilot instead (a zero-turn ACP `session/new`, no AI credits), and
    # answers for an environment token too, since copilot reads those as well.
    #
    # A note on what the bypass phases below do and no longer do for copilot.
    # Its control launch used to be a bare `copilot --acp`, so every shell call
    # raised `session/request_permission` and the step files existed only
    # because oneharness answered it — the ACP permission path came free with
    # the freeze assertion. It no longer does: a controlled run now carries the
    # mode's own flags, so under `--mode bypass` copilot is told allow-all up
    # front and asks nothing. That is the point (the controlled run is under the
    # same policy an uncontrolled one is), but it moves the permission path's
    # proof to `oh_control_mode_enforce`, which drives a turn under the gating
    # `--mode default` and requires it to end.
    copilot)
      oh_copilot_login_ready "$default_bin" || {
        note "  SKIP Copilot auth: copilot cannot open a session (run \`copilot login\`, or set COPILOT_GITHUB_TOKEN)"
        skipped+=("$id")
        continue
      }
      export OH_MODEL="${COPILOT_E2E_MODEL:-}"
      ;;
    *)
      export OH_MODEL="${OH_MODEL:-}"
      ;;
  esac
  phase_started=$SECONDS
  # Where a phase says the provider refused, it says so in a FILE: every phase
  # below runs in a subshell, so a variable it set would be gone by the time
  # the verdict is written.
  OH_NOT_RUN_FILE="$(mktemp)"
  export OH_NOT_RUN_FILE
  mode_gap="$(known_gap "$id" control-mode)"
  # Both phases run in a subshell so this harness's verdict cannot end the run:
  # `fail` exits, and aborting here would leave every harness after this one
  # unexercised with nothing saying so — the same silent partial coverage
  # OH_E2E_NO_SKIP exists to prevent, arrived at from the other direction. One
  # CI run should say what all six harnesses did, not just the first to break.
  #
  # `|| exit $?` on each phase, and not for style: a subshell that is itself
  # the left side of an `||` runs with `set -e` SUPPRESSED, so a phase's plain
  # non-zero return would be ignored and the phases after it would run anyway.
  # A `fail` still exits by itself, but a provider refusal returns — and
  # without this every later phase spent another refused call, and the first
  # refusal would have masked a genuine failure after it.
  phase_status=0
  (
    note "» $id: a real turn must actually STOP when interrupted"
    oh_control_enforce "$id" "$mechanism" || exit $?
    note "» $id: an interrupt carrying --input must STOP the turn and DO the new work"
    oh_control_redirect_enforce "$id" || exit $?
    note "» $id: a named handle must CONTINUE one conversation, or refuse to — never start over quietly"
    oh_control_session_enforce "$id" "$mechanism" || exit $?
    if [ "$id" = codex ]; then
      # Codex-scoped: its app-server is the one mechanism that states the
      # thread's model before the turn (`observed_model`). A model this
      # identity cannot serve is a loud refusal there, never a silent pass.
      note "» $id: a [harness.codex] model must reach the controlled turn, and the server must say it runs it"
      oh_control_model_enforce "$id" "${CODEX_E2E_MODEL:-gpt-5.6-sol}" || exit $?
    fi
    if [ -n "$mode_gap" ]; then
      note "» $id: KNOWN GAP, not run — a controlled turn under the mode's OWN policy"
      note "    $mode_gap"
    else
      note "» $id: a controlled turn must run under the mode's OWN policy, not one invented for the wire"
      oh_control_mode_enforce "$id"
    fi
  ) || phase_status=$?
  refusal="$(cat "$OH_NOT_RUN_FILE" 2>/dev/null || true)"
  rm -f "$OH_NOT_RUN_FILE"
  unset OH_NOT_RUN_FILE
  if [ "$phase_status" -eq 0 ] && [ -n "$mode_gap" ]; then
    # Everything this harness CAN prove, it proved — and the phase it cannot
    # is named in the verdict rather than left out of it.
    gaps+=("$id (control-mode: a controlled turn under --mode default does not end)")
    note "  $id: known gap reported after $(elapsed $((SECONDS - phase_started)))"
  elif [ "$phase_status" -eq 0 ]; then
    proven+=("$id")
    note "  $id proven in $(elapsed $((SECONDS - phase_started)))"
  elif [ -n "$refusal" ]; then
    # Not a verdict on this feature at all: the harness's own provider
    # answered the request and declined it, so no turn ever ran.
    refused+=("$refusal")
    note "  NOT RUN: $id after $(elapsed $((SECONDS - phase_started))) — $refusal"
  else
    failed+=("$id")
    note "  FAILED: $id after $(elapsed $((SECONDS - phase_started))) — see its evidence above; continuing so this run reports every harness"
  fi
done

# Every shared app-server a controlled codex turn started is measured over its
# whole life; wait for each to linger out before reporting.
oh_wait_pooled_servers

oh_control_report_outcome "${proven[*]-}" "${skipped[*]-}" "$(elapsed $SECONDS)" \
  "${failed[*]-}" "${refused[*]-}" "${gaps[*]-}"
