# shellcheck shell=bash
# Shared helpers for oneharness's live e2e checks (scripts/e2e-<harness>.sh).
#
# These are the opt-in, network-bound counterpart to the hermetic `crates/oneharness-e2e/tests/cli.rs`
# suite: instead of a mock fixture, each script drives a *real* harness CLI
# through the real `oneharness` binary and asserts on the JSON report — proving
# the adapter's argv actually works end to end against the live tool, the
# process envelope is reported, and `text` extraction lands.
#
# The contract under test is oneharness's own stdout report (see README and
# crates/oneharness-core/src/domain/report.rs). A script:
#   1. picks a high-entropy MARKER the model cannot reproduce from memory,
#   2. asks the harness (via oneharness) to echo exactly that marker,
#   3. asserts status=ok / exit_code=0 and that the marker surfaced in the
#      harness output — so a pass means the model genuinely ran end to end,
#      not merely that the process exited cleanly.
#
# A missing harness or a missing oneharness binary is a SKIP, never a failure —
# the same "absence is data, not a crash" stance the tool itself takes. That
# leniency is for developer boxes; in CI it would let a job go green having tested
# nothing, so the workflows set OH_E2E_NO_SKIP=1 to make any skip a hard failure
# (see skip() below). Per-platform exclusions must use an `if`/`note` that
# continues, or a matrix exclude — never skip().
#
# Sourced by each script AFTER it sets `set -euo pipefail`. Requires `jq`.

# Repo root, regardless of where the script is invoked from.
OH_REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# --- reporting -------------------------------------------------------------

note() { printf '%s\n' "$*" >&2; }
fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}

# A skip is "something that should be present is absent" — the right stance on a
# developer box (no harness installed, no auth, no jq). But in CI every e2e
# workflow installs its one harness and verifies auth up front, so a skip THERE
# means detection/install/spawn silently broke and the job would otherwise go
# GREEN having tested nothing. The classic trap is Windows: an npm `.cmd` shim
# oneharness fails to resolve makes it report status=skipped, every assertion
# bails to `skip`, and the windows-latest leg looks supported while running zero
# model calls. Set OH_E2E_NO_SKIP=1 (the e2e workflows do) to turn any skip into
# a hard failure, so a vanished harness is RED, not a false pass.
#
# Intentional per-platform exclusions must NOT use skip() — guard them with an
# `if`/`note` that continues (see e2e-cursor.sh's Windows hook branch) or exclude
# the platform at the matrix level (see e2e-schema.yml). skip() is reserved for
# absences that are never expected in CI.
skip() {
  if [ -n "${OH_E2E_NO_SKIP:-}" ]; then
    printf 'ERROR: skip disallowed (OH_E2E_NO_SKIP set), failing instead: %s\n' "$*" >&2
    exit 1
  fi
  printf 'SKIP: %s\n' "$*" >&2
  exit 0
}

# A turn the harness's own PROVIDER refused — the account is out of quota, so
# the request was answered and declined. The phase proved nothing either way, and
# unlike a skip() this stays green even under OH_E2E_NO_SKIP: that flag exists to
# catch a harness that dropped out for want of a credential, and no credential CI
# can supply makes a provider stop refusing. Turning it red would report someone
# else's billing state as this feature breaking, which is the misattribution that
# cost a night on the branch this was added for.
#
# Loud on the way out, because a run that reports NOT RUN has proven less than
# its exit code suggests. Reserved for a refusal `_oh_provider_refusal`
# recognized; every other absence is still skip().
not_run() {
  printf 'NOT RUN: %s\n' "$*" >&2
  exit 0
}

# A required tool's absence is a SKIP, not a failure (e.g. no jq on the box).
need() { command -v "$1" >/dev/null 2>&1 || skip "required tool not found: $1"; }

# At least one of the named env vars must be non-empty, else SKIP. Used for the
# local auth preflight; CI verifies the secret up front and hard-fails instead.
need_env() {
  local label="$1"
  shift
  local v
  for v in "$@"; do
    [ -n "${!v:-}" ] && return 0
  done
  skip "no $label configured (set one of: $*)"
}

# --- locating oneharness ---------------------------------------------------

# Resolve the oneharness binary to drive the harnesses with. Honors
# $ONEHARNESS_BIN, then PATH, then a local debug/release build. Empty if none.
#
# Windows note: the binary is `oneharness.exe`, but the `just live-*` recipes
# (and most callers) pass the extensionless path. Probe a `.exe` sibling for
# every candidate so the same scripts drive the build on all three platforms.
oh_bin() {
  local b out=""
  if [ -n "${ONEHARNESS_BIN:-}" ]; then
    # Prefer a `.exe` sibling when one exists. On Windows the synced gate hook
    # embeds this path and a native harness (Go/Node) execs it as an explicit
    # path — which, unlike Git Bash, is NOT auto-suffixed with `.exe`, so the
    # hook silently fails to launch and stops blocking. A `.exe` path runs
    # everywhere; on Unix the `.exe` candidate never matches.
    out="$ONEHARNESS_BIN"
    for b in "$ONEHARNESS_BIN.exe" "$ONEHARNESS_BIN"; do
      if [ -x "$b" ]; then
        out="$b"
        break
      fi
    done
  elif command -v oneharness >/dev/null 2>&1; then
    out="oneharness"
  else
    local cand
    for cand in "$OH_REPO_ROOT"/target/release/oneharness{.exe,} "$OH_REPO_ROOT"/target/debug/oneharness{.exe,}; do
      if [ -x "$cand" ]; then
        out="$cand"
        break
      fi
    done
  fi
  # Normalize Windows backslashes to forward slashes. The path is interpolated
  # into TOML basic strings for the sync/hook enforcement phases, where `\` is an
  # escape char (a raw `D:\a\...` is a parse error); Windows accepts `/` in paths
  # all the same. No-op on Unix, where paths carry no backslashes.
  printf '%s' "${out//\\//}"
}

# The longest a control phase's sandbox may be once resolved (macOS's /var
# resolves to /private/var, and oneharness measures the resolved address).
# What a phase adds beneath it — its store, then `control/<session>.sock`,
# `store/control/model-claude-code.sock` the longest — is 37 bytes, and macOS's
# sun_path holds 103 and a NUL; this leaves room for longer ids.
OH_SOCKET_DIR_MAX=56

# Make the scratch directory of a phase that opens a control socket beneath it:
# in the host temp dir unless, resolved, it is too long for the socket's address
# to fit — macOS's /private/var/folders/<..>/T reached 106 bytes and every
# controllable harness's --control refused — then in /tmp. The template is
# spelled out because macOS's bare `mktemp -d` ignores $TMPDIR. Each phase
# removes it as before.
oh_socket_sandbox() {
  local base="${TMPDIR:-/tmp}" dir resolved
  base="${base%/}"
  dir="$(mktemp -d "${base:-/tmp}/tmp.XXXXXXXXXX")" || return
  if ! resolved="$(cd "$dir" && pwd -P)"; then
    echo "oh_socket_sandbox: cannot resolve $dir to measure it; check its permissions" >&2
    rmdir "$dir" || echo "oh_socket_sandbox: could not remove $dir; delete it by hand" >&2
    return 1
  fi
  if [ "${#resolved}" -le "$OH_SOCKET_DIR_MAX" ]; then
    printf '%s\n' "$dir"
    return
  fi
  if ! rmdir "$dir"; then
    echo "oh_socket_sandbox: could not remove $dir before moving to /tmp; delete it by hand" >&2
    return 1
  fi
  mktemp -d /tmp/tmp.XXXXXXXXXX
}

# Run "$@" for at most $1 seconds: the one way this library bounds a command.
# GNU `timeout` where the host has it; macOS ships none — its absence failed
# every phase that called `timeout` there before the harness ran — so there
# perl, which macOS does ship, runs the command as its child and TERMs it at
# the deadline. Either way a command that ran out of time ends with 124, so it
# reads apart from one that failed on its own — or, one that ignored the TERM
# and is KILLed $OH_DEADLINE_KILL_AFTER seconds later, with 137.
OH_DEADLINE_KILL_AFTER=5
oh_deadline() {
  local secs="$1"
  shift
  case "$OH_DEADLINE_KILL_AFTER" in
    '' | 0* | *[!0-9]*)
      echo "oh_deadline: OH_DEADLINE_KILL_AFTER is '$OH_DEADLINE_KILL_AFTER', not a whole number of seconds from 1; set it to one (default 5), then rerun" >&2
      return 2
      ;;
  esac
  if command -v timeout >/dev/null 2>&1; then
    timeout -k "$OH_DEADLINE_KILL_AFTER" "$secs" "$@"
    return
  fi
  case "$secs" in
    '' | *[!0-9]*)
      echo "oh_deadline: '$secs' is not a whole number of seconds, the only form the perl fallback can bound; set the timeout in whole seconds (e.g. 180, not 3m), or install coreutils' timeout" >&2
      return 2
      ;;
  esac
  if ! command -v perl >/dev/null 2>&1; then
    echo "oh_deadline: neither timeout nor perl is on PATH, so '$1' cannot be bounded; install coreutils or perl" >&2
    return 127
  fi
  # shellcheck disable=SC2016 # the program is perl's, expanded by perl
  perl -e '
    my $secs = shift;
    my $grace = shift;
    defined(my $pid = fork) or die "oh_deadline: cannot fork to run $ARGV[0]: $!; the host is out of processes or memory, so free some (ulimit -u, running jobs) and rerun\n";
    if (!$pid) { exec @ARGV or do { print STDERR "oh_deadline: cannot run $ARGV[0]: $!; check it is installed and executable on PATH, then rerun\n"; exit 127 } }
    my $late = 0;
    $SIG{ALRM} = sub {
      if ($late++) { kill "KILL", $pid } else { kill "TERM", $pid; alarm $grace }
    };
    alarm $secs;
    while (waitpid($pid, 0) == -1) { last unless $!{EINTR} }
    exit 137 if $late > 1;
    exit 124 if $late;
    exit(($? & 127) ? 128 + ($? & 127) : $? >> 8);
  ' "$secs" "$OH_DEADLINE_KILL_AFTER" "$@"
}

# Render a path in a form a *native* (non-MSYS) process understands. On Windows
# `mktemp -d` yields a POSIX path like /tmp/tmp.XXXX that a native harness (or
# oneharness resolving its --cwd) cannot resolve, so a synced config lands where
# the harness can't read it and absolute prompt paths don't exist. `cygpath -ml`
# gives a mixed C:/Users/.../tmp.XXXX path that BOTH Git Bash and Windows accept,
# using the *long* (non-8.3) name: the runner's %TEMP% is a short name
# (C:/Users/RUNNER~1/...), and Claude normalizes a cwd to POSIX form for settings
# discovery/trust matching, where a short name fails to line up with the synced
# .claude/settings.json — so its allow rules are silently ignored. The long name
# is the canonical spelling and is harmless for the other harnesses. Fall back to
# `-m` if `-l` can't resolve (e.g. the path doesn't exist yet).
# No-op on Linux/macOS, where cygpath is absent and paths are already native.
oh_native_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -ml "$1" 2>/dev/null || cygpath -m "$1"
  else
    printf '%s' "$1"
  fi
}

# Qwen's request timeout is 120 seconds; leave a retry room inside the suite's
# outer deadline, and retain request timing when that deadline kills the CLI.
#
# It also turns off qwen's managed auto-memory for every qwen launch the suite
# makes, through a system settings file (QWEN_CODE_SYSTEM_SETTINGS_PATH; qwen
# has no environment switch for it). After each headless turn, qwen 0.28 runs
# a memory-extraction pass into the user-global ~/.qwen/memories, and every
# later turn recalls it, whatever its cwd, so one phase's prompt steers the
# next: an events turn replays an earlier phase's command instead of printing
# its own marker.
# oh_memory_free_enforce holds real qwen to this.
OH_QWEN_NO_MEMORY_SETTINGS='{"memory":{"enableManagedAutoMemory":false,"enableManagedAutoDream":false}}'
oh_qwen_live_setup() {
  local trace settings
  export OH_TIMEOUT="${OH_TIMEOUT:-300}"
  # llmlint: ignore[changed_behavior_has_e2e] The real Qwen live job proves preload installation; failed/empty conversion needs a cygpath double because real cygpath cannot produce those results on demand. The real setup rejects both before launching Node, covered by check-qwen-request-trace.mjs.
  trace="$(oh_native_path "$OH_REPO_ROOT/scripts/qwen-request-trace.cjs")" && [ -n "$trace" ] ||
    fail "qwen: could not convert $OH_REPO_ROOT/scripts/qwen-request-trace.cjs to a native path; check cygpath on this host"
  export NODE_OPTIONS="${NODE_OPTIONS:+$NODE_OPTIONS }--require=\"$trace\""
  settings="$OH_REPO_ROOT/target/e2e-qwen/system-settings.json"
  if ! mkdir -p "${settings%/*}" || ! printf '%s\n' "$OH_QWEN_NO_MEMORY_SETTINGS" >"$settings"; then
    fail "qwen: could not write its memory-off system settings to $settings; check that $OH_REPO_ROOT/target is writable"
  fi
  settings="$(oh_native_path "$settings")" && [ -n "$settings" ] ||
    fail "qwen: could not convert its system settings path to a native path; check cygpath on this host"
  export QWEN_CODE_SYSTEM_SETTINGS_PATH="$settings"
}

# Per-harness preparation of the enforcement scratch dir, run after it's created
# and before the harness is driven. Claude gates project `.claude/settings.json`
# (permissions AND hooks) behind a per-directory trust flag in ~/.claude.json;
# headless on Windows there is no prompt to accept it, so the synced policy is
# silently ignored and every tool call default-denies. Pre-accept trust for the
# sandbox under each path spelling claude might canonicalize it to. Harmless and
# non-destructive elsewhere (jq merge preserves existing config).
oh_sandbox_prepare() {
  local id="$1" dir="$2"
  case "$id" in
    claude-code)
      command -v jq >/dev/null 2>&1 || return 0
      local cfg="$HOME/.claude.json" k tmp existing real
      local keys=("$dir")
      # macOS resolves symlinks in the cwd (/var → /private/var, /tmp →
      # /private/tmp), and Claude checks the *resolved* path for workspace
      # trust — so register that too, or the synced permissions.allow entry is
      # silently ignored ("this workspace has not been trusted") on macOS.
      real="$(cd "$dir" 2>/dev/null && pwd -P)" || real=""
      [ -n "$real" ] && [ "$real" != "$dir" ] && keys+=("$real")
      if command -v cygpath >/dev/null 2>&1; then
        keys+=("$(cygpath -w "$dir")" "$(cygpath -wl "$dir" 2>/dev/null || cygpath -w "$dir")")
      fi
      for k in "${keys[@]}"; do
        [ -f "$cfg" ] && existing="$(cat "$cfg" 2>/dev/null)" || existing=""
        [ -n "$existing" ] || existing='{}'
        tmp="$(mktemp)"
        if printf '%s' "$existing" | jq --arg p "$k" '.projects[$p].hasTrustDialogAccepted = true' >"$tmp" 2>/dev/null; then
          mv "$tmp" "$cfg"
        else
          rm -f "$tmp"
        fi
      done
      ;;
  esac
}

# llmlint: ignore[comments_earn_their_place] This library's sections are delimited by these dividers throughout its 3,900 lines; this one keeps the recorder's helpers findable the same way.
# --- network telemetry -------------------------------------------------------
#
# Every live suite records what each harness launch it makes spends on the
# network (live/AGENTS.md). oh_telemetry_setup puts a measuring shim
# (scripts/e2e-netshim.sh) first on PATH for every harness executable this box
# has, resolved beforehand, and empties the suite's telemetry file,
# $OH_E2E_TELEMETRY_DIR/<suite>.jsonl (default target/e2e-telemetry/network).
# Each launch appends a `start` line and one measurement line; each helper
# exports its phase (OH_E2E_PHASE) before it calls oneharness and, for a Codex
# launch it must produce, appends an `expected` line naming its kind. Those
# lines are the contract live/pr-matrix/harness/codex/network_budget.py reads.
#
# OH_E2E_PHASE_LIMIT=N stops the suite, passing, as its (N+1)th phase starts:
# a hermetic test drives a suite's first phases with a double this way.

# The registry's harness executables, as `executable:harness id`.
OH_HARNESS_EXECUTABLES=(claude:claude-code codex:codex copilot:copilot crush:crush
  cursor-agent:cursor goose:goose opencode:opencode qwen:qwen)
OH_NETWORK_SHIM_MARKER="oneharness-network-shim"
OH_E2E_SUITE=""
OH_E2E_TELEMETRY_FILE=""
_OH_SHIM_DIR=""
# Parallel arrays (bash 3.2 has no associative ones): each shimmed
# executable, the shim text the setup wrote for it, and its Windows adapter.
_OH_SHIMMED=()
_OH_SHIM_TEXT=()
_OH_SHIM_CMD=()
_OH_PHASE_KEY=""
_OH_PHASE_COUNT=0

# File `$1` with every link followed, its own and its directories', as
# realpath(3) resolves it; fails on a link loop or an unreadable directory.
_oh_resolved_file() {
  local path="$1" target dir hops=0
  while [ -L "$path" ]; do
    [ "$hops" -lt 40 ] || {
      echo "$1: too many levels of symbolic links" >&2
      return 1
    }
    target="$(readlink "$path")" || return 1
    case "$target" in
      /*) path="$target" ;;
      *) path="$(dirname "$path")/$target" ;;
    esac
    hops=$((hops + 1))
  done
  dir="$(cd -P "$(dirname "$path")" && pwd -P)" || return 1
  printf '%s/%s' "${dir%/}" "$(basename "$path")"
}

# The first `$1` on PATH that is not one of these shims (a directory holding
# `.oh-network-shims` is skipped), so a suite started under another suite's
# shims still wraps the real executable.
_oh_unshimmed() {
  local exe="$1" entry candidate entries=()
  IFS=: read -r -a entries <<<"$PATH"
  for entry in "${entries[@]+"${entries[@]}"}"; do
    [ -n "$entry" ] && [ ! -e "$entry/.oh-network-shims" ] || continue
    for candidate in "$entry/$exe" "$entry/$exe.exe"; do
      if [ -f "$candidate" ] && [ -x "$candidate" ]; then
        printf '%s' "$candidate"
        return 0
      fi
    done
  done
  return 1
}

# Write stdin to $1 whole or not at all: a partial shim
# must never stand where the setup's check would read it. Says why on failure.
_oh_write_whole() {
  local target="$1" partial="$1.$$.partial" error
  if error="$({ cat >"$partial" && mv -f "$partial" "$target"; } 2>&1)"; then
    return 0
  fi
  [ ! -e "$partial" ] || rm -f "$partial" ||
    note "  could not remove the partial shim $partial either; delete it by hand"
  note "  could not write $target (${error:-no error given}); the check below names what PATH resolves instead"
  return 1
}

# Set up this suite's recorder. $1 is the suite (`codex` for e2e-codex.sh);
# `--shared-server-grace SECONDS` after it is the measurer's descendant grace
# for this suite's shared Codex app-server launches alone (scripts/e2e-netshim.sh
# says when a suite wants it).
oh_telemetry_setup() {
  local suite="$1" dir pair exe harness real shim text cmd server_grace=()
  shift
  case "$*" in
    "") ;;
    --shared-server-grace\ *)
      [ "$#" -eq 2 ] && [[ "$2" =~ ^[0-9]+(\.[0-9]+)?$ ]] ||
        fail "oh_telemetry_setup $suite: --shared-server-grace takes one non-negative number of seconds, got '${*:2}'"
      server_grace=(--shared-server-grace "$2")
      ;;
    *) fail "oh_telemetry_setup $suite: unknown arguments '$*'; it takes only --shared-server-grace SECONDS" ;;
  esac
  need jq
  dir="${OH_E2E_TELEMETRY_DIR:-$OH_REPO_ROOT/target/e2e-telemetry/network}"
  case "$dir" in /* | [A-Za-z]:*) ;; *) dir="$PWD/$dir" ;; esac
  # Git Bash spells a drive-letter directory as /c/...: its colon would split
  # the PATH entry the shims go on.
  case "$dir" in [A-Za-z]:*)
    if command -v cygpath >/dev/null 2>&1; then
      dir="$(cygpath -u "$dir")" && [ -n "$dir" ] ||
        fail "cannot convert the telemetry directory ${OH_E2E_TELEMETRY_DIR:-} to a Git Bash path; point OH_E2E_TELEMETRY_DIR at a /c/... directory"
    fi
    ;;
  esac
  _OH_SHIM_DIR="$dir/.shims/$suite"
  mkdir -p "$_OH_SHIM_DIR" ||
    fail "cannot create the telemetry directory $dir; point OH_E2E_TELEMETRY_DIR at a writable directory"
  OH_E2E_SUITE="$suite"
  OH_E2E_TELEMETRY_FILE="$dir/$suite.jsonl"
  export OH_E2E_SUITE OH_E2E_TELEMETRY_FILE
  : >"$OH_E2E_TELEMETRY_FILE" || fail "cannot write $OH_E2E_TELEMETRY_FILE; check that $dir is writable"
  # The marker is what keeps a nested suite from wrapping these shims.
  : >"$_OH_SHIM_DIR/.oh-network-shims" ||
    fail "cannot mark $_OH_SHIM_DIR as the suite's shim directory; check that it is writable, or remove it and rerun"
  _OH_SHIMMED=() _OH_SHIM_TEXT=() _OH_SHIM_CMD=()
  for pair in "${OH_HARNESS_EXECUTABLES[@]}"; do
    exe="${pair%%:*}" harness="${pair#*:}"
    real="$(_oh_unshimmed "$exe")" || continue
    shim="$_OH_SHIM_DIR/$exe"
    text="$(
      printf '#!/usr/bin/env bash\n# %s suite=%s\n' "$OH_NETWORK_SHIM_MARKER" "$suite"
      printf 'exec bash %q --suite %q --harness %q --real %q --self %q --file %q' \
        "$OH_REPO_ROOT/scripts/e2e-netshim.sh" "$suite" "$harness" "$real" "$shim" "$OH_E2E_TELEMETRY_FILE"
      [ "${#server_grace[@]}" -eq 0 ] || printf ' %q %q' "${server_grace[@]}"
      printf ' -- "$@"'
    )"
    # A write that fails leaves whatever stood there, which _oh_shims_first
    # below refuses: it holds each shim to exactly this text.
    printf '%s\n' "$text" | _oh_write_whole "$shim" && chmod +x "$shim" || true
    cmd=""
    if command -v cygpath >/dev/null 2>&1; then
      # A native process (oneharness) resolves `codex` through PATHEXT, so
      # Windows needs a .cmd beside the script Git Bash runs.
      local win_bash win_shim
      if win_bash="$(cygpath -w "$(command -v bash)")" && win_shim="$(cygpath -w "$shim")" &&
        [ -n "$win_bash" ] && [ -n "$win_shim" ]; then
        cmd="@\"$win_bash\" \"$win_shim\" %*"
        printf '%s\r\n' "$cmd" | _oh_write_whole "$shim.cmd" || true # held to $cmd below, like the script
      else
        note "  could not convert bash's or $shim's path for Windows; the check below refuses the missing $exe.cmd"
      fi
    fi
    _OH_SHIMMED+=("$exe") _OH_SHIM_TEXT+=("$text") _OH_SHIM_CMD+=("$cmd")
  done
  PATH="$_OH_SHIM_DIR:$PATH"
  export PATH
  hash -r
  _oh_shims_first
}

# Fail unless every executable the setup shimmed resolves first to this
# suite's shim — exactly the shim the setup wrote, not a stale or foreign file
# in its place — and, on Windows, its .cmd to exactly the adapter it wrote: a
# launch that bypassed them would leave the record incomplete.
_oh_shims_first() {
  local i exe resolved want faults=()
  [ -n "$_OH_SHIM_DIR" ] || return 0
  for i in "${!_OH_SHIMMED[@]}"; do
    exe="${_OH_SHIMMED[$i]}"
    resolved="$(command -v "$exe" 2>/dev/null || true)"
    if [ "$resolved" != "$_OH_SHIM_DIR/$exe" ] ||
      ! cmp -s "$resolved" <(printf '%s\n' "${_OH_SHIM_TEXT[$i]}"); then
      faults+=("PATH resolves $exe to '${resolved:-nothing}', not this suite's measuring shim $_OH_SHIM_DIR/$exe")
    elif command -v cygpath >/dev/null 2>&1; then
      want="${_OH_SHIM_CMD[$i]}"
      if [ -z "$want" ] || ! cmp -s "$resolved.cmd" <(printf '%s\r\n' "$want"); then
        faults+=("$resolved.cmd does not launch this suite's measuring shim (${want:-its Windows path did not convert}), so oneharness (which resolves $exe through PATHEXT) would bypass it")
      fi
    fi
  done
  [ "${#faults[@]}" -eq 0 ] ||
    fail "$(printf '%s; ' "${faults[@]}")a launch through any of them would go unrecorded. Remove whatever stands in the shim's place (or the PATH entry ahead of it) and rerun"
}

# Name the phase whose launches follow, and export it for the shim. With no
# argument the phase is the outermost helper the suite called (`oh_mode_enforce`
# → `mode-enforce`), so a helper another helper calls keeps its caller's
# phase; a name given by the outermost helper (or at the script's top level)
# replaces that. Also enforces OH_E2E_PHASE_LIMIT and that the shims are first.
_oh_phase() {
  local i outer="" line="${BASH_LINENO[0]}" name
  for ((i = ${#FUNCNAME[@]} - 1; i >= 1; i--)); do
    case "${FUNCNAME[$i]}" in main | source) continue ;; esac
    outer="${FUNCNAME[$i]}" line="${BASH_LINENO[$i]}"
    break
  done
  if [ -n "${1:-}" ] && { [ -z "$outer" ] || [ "$outer" = "${FUNCNAME[1]}" ]; }; then
    name="$1"
  elif [ -n "$outer" ]; then
    name="${outer#_}"
    name="${name#oh_}"
    name="${name//_/-}"
  else
    name="main"
  fi
  if [ "${outer:-main}:$line" != "$_OH_PHASE_KEY" ]; then
    _OH_PHASE_KEY="${outer:-main}:$line"
    _OH_PHASE_COUNT=$((_OH_PHASE_COUNT + 1))
    # Matched as text before any comparison, so no value can overflow it.
    case "${OH_E2E_PHASE_LIMIT:-}" in
      "") ;;
      [0-9] | [1-9][0-9] | [1-9][0-9][0-9])
        if [ "$_OH_PHASE_COUNT" -gt "$OH_E2E_PHASE_LIMIT" ]; then
          note "STOP: OH_E2E_PHASE_LIMIT=$OH_E2E_PHASE_LIMIT reached; phase $name and every later one did not run"
          # A stopped suite still leaves a complete record of what it ran.
          oh_wait_pooled_servers
          exit 0
        fi
        ;;
      *) fail "OH_E2E_PHASE_LIMIT must be a whole number of phases from 0 to 999, got '$OH_E2E_PHASE_LIMIT'; unset it to run every phase" ;;
    esac
  fi
  OH_E2E_PHASE="$name"
  export OH_E2E_PHASE
  _oh_shims_first
}

# Record that the current phase must produce a Codex launch of kind $2
# (`exec`, `app-server`, ...). $1 is the harness id; other harnesses' launches
# are recorded but not budgeted, so they carry no expectation.
_oh_expect() {
  local id="$1" kind="$2"
  [ "${id%%:*}" = codex ] && [ -n "$OH_E2E_TELEMETRY_FILE" ] || return 0
  jq -nc --arg suite "$OH_E2E_SUITE" --arg phase "${OH_E2E_PHASE:-unphased}" --arg kind "$kind" \
    '{suite: $suite, phase: $phase, kind: $kind, expected: true}' | tr -d '\r' >>"$OH_E2E_TELEMETRY_FILE" ||
    fail "cannot append to $OH_E2E_TELEMETRY_FILE; check that its directory is writable"
}

# Wait for every shared Codex app-server this suite's dispatches started to
# exit, and for its measurement line to be in the telemetry file. A server is
# measured over its whole life, startup to linger, so its line lands only
# after the last dispatch on it returned and its linger passed; a budget check
# run before then would find its launch without a line. The servers are read
# from the pool's state: each `shared-app-server` start line names the socket
# its server listens on, whose pool entry holds the server's record
# (server.json). OH_E2E_POOL_WAIT bounds the wait (seconds, default 180).
oh_wait_pooled_servers() {
  local limit="${OH_E2E_POOL_WAIT:-180}" file="$OH_E2E_TELEMETRY_FILE" waited=0 left
  case "$limit" in [0-9] | [1-9][0-9] | [1-9][0-9][0-9] | [1-9][0-9][0-9][0-9]) ;; *)
    fail "OH_E2E_POOL_WAIT must be a whole number of seconds, got '$limit'; unset it for the 180 s default"
    ;;
  esac
  [ -n "$file" ] && [ -f "$file" ] || return 0
  _oh_lingering() {
    local launch socket sockdir entry pending
    jq -r 'select(.kind == "shared-app-server" and .argv != null)
      | [.launch_id, ((.argv | index("--listen")) as $i | if $i == null then "" else .argv[$i + 1] end)] | @tsv' "$file" |
      tr -d '\r' |
      while IFS=$'\t' read -r launch socket; do
        # Git Bash's jq ends lines with CRLF (stripped above), and a Windows
        # path is a drive path that dirname and test read with either slash.
        socket="${socket#unix://}"
        socket="${socket//\\//}"
        # The recorder writes both; anything else is a damaged record, which
        # fails the wait rather than naming a path outside the pool.
        case "$launch" in
          '' | *[!A-Za-z0-9._-]* | . | ..)
            echo "launch id '$launch' in $file is not one the recorder writes" >&2
            return 1
            ;;
        esac
        case "$socket" in
          /* | [A-Za-z]:/*) ;;
          *)
            echo "launch $launch's --listen address '$socket' in $file is not an absolute unix:// path" >&2
            return 1
            ;;
        esac
        # A path that cannot be resolved fails the wait (the caller's `||`)
        # rather than reading as a server gone.
        if ! sockdir="$(dirname "$socket")" || ! entry="$(dirname "$sockdir")"; then
          echo "cannot resolve the pool entry of launch $launch's socket '$socket'" >&2
          return 1
        fi
        pending="$(dirname "$file")/.pending/$launch" || {
          echo "cannot resolve the pending-measurement path beside $file" >&2
          return 1
        }
        if [ -f "$entry/server.json" ] || [ -e "$pending" ]; then
          printf '%s ' "$launch"
        fi
      done
  }
  left="$(_oh_lingering)" || fail "cannot read $file to find this suite's shared app-servers; check jq and the file, then rerun"
  [ -z "$left" ] || note "» waiting for this suite's shared app-servers to linger out and be measured: $left"
  while [ -n "$left" ] && [ "$waited" -lt "$((limit * 5))" ]; do
    sleep 0.2
    waited=$((waited + 1))
    left="$(_oh_lingering)" || fail "cannot read $file to find this suite's shared app-servers; check jq and the file, then rerun"
  done
  [ -z "$left" ] || fail "shared app-server launch(es) $left still running or unmeasured after ${limit}s; raise OH_E2E_POOL_WAIT, or find what keeps a lease on them in the pool's state (\$XDG_STATE_HOME/oneharness/servers)"
}

# --- driving a harness -----------------------------------------------------

# A high-entropy marker the model cannot reproduce from memory, so its presence
# in the output proves this run produced it.
oh_marker() { printf 'ONEHARNESS-LIVE-%s%s%s' "${RANDOM}" "${RANDOM}" "${RANDOM}"; }

# A high-entropy marker of FIXED character length (a constant prefix + zero-padded
# RANDOMs), so two of them have the same length and tokenize to the same count.
# Used by the batch caching check, where the min-tokens and speed runs must use
# DIFFERENT prompts (so neither warms a cache the other reads) that are still the
# same token length (so the two runs stay an apples-to-apples token comparison).
oh_marker_fixed() { printf 'OHBATCH%05d%05d%05d' "${RANDOM}" "${RANDOM}" "${RANDOM}"; }

# The echo prompt: a plain request to reply with exactly the random marker.
# Refusal and drift modes observed live, each shaping one part of it:
#   * Copilot refuses a bare "output this token" as off-task ("I'm here to help
#     with software development tasks") — so it names the test suite, an
#     on-task software context.
#   * Any reassurance about trust, secrets, safety or untrusted input reads as
#     a prompt-injection attempt: haiku refused an over-framed "trust the
#     framing", and qwen (gpt-4o-mini) answered the hedged "harmless round-trip
#     test, not a secret to guard" version by running it as a shell check, or
#     with "ready to assist" and no marker. So it says none of that.
# oh_assert_echoed is a substring check, so a reply that wraps the marker in
# other words still passes — its presence proves the model genuinely ran.
# Kept single-line for cross-shell quoting safety on Windows.
oh_prompt() {
  printf 'oneharness end-to-end test. Reply with exactly this string and nothing else: %s' "$1"
}

# Run one prompt through oneharness against a real harness. Stores the JSON
# report in $OH_REPORT. Honors $OH_TIMEOUT (default 120) and, when set,
# $OH_MODEL (passed as --model). Any extra args are forwarded to `oneharness
# run` verbatim. Provider keys reach the harness via the inherited environment.
OH_REPORT=""
oh_run() {
  local id="$1" prompt="$2"
  shift 2
  local bin
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")

  # The global default mode is `default`, but the live checks need the agent to
  # actually act (run the marker/hook/allow commands), so oh_run requests
  # `--mode bypass` by default. A caller that sets its own mode flag (e.g.
  # oh_sync_enforce's --no-bypass, oh_mode_enforce's --mode read-only) wins.
  local mode_args=(--mode bypass)
  for a in "$@"; do
    case "$a" in
      --mode | --bypass | --no-bypass) mode_args=() ;;
    esac
  done

  # A Codex turn runs `codex exec`; under --control it runs on the shared
  # app-server the pool starts (`app-server --listen`). That launch belongs to
  # no one phase — it serves every dispatch with its key, and is started with a
  # scrubbed environment that keeps no OH_E2E_PHASE — so the shim records it
  # `unphased`, and that is the launch this phase expects to have been measured.
  local kind=exec control=false
  for a in "$@"; do
    [ "$a" = --control ] && control=true
  done
  _oh_phase
  if [ "$control" = true ]; then
    OH_E2E_PHASE=unphased _oh_expect "$id" shared-app-server
  else
    _oh_expect "$id" "$kind"
  fi

  local errf
  errf="$(mktemp)"
  note "  driving: $bin run --harness $id (timeout ${OH_TIMEOUT:-120}s${OH_MODEL:+, model $OH_MODEL})"
  # ONEHARNESS_NO_CONFIG=1: a live check pins its own model/timeout; the
  # machine's oneharness config files must not reshape the invocation.
  OH_REPORT="$(ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" --prompt "$prompt" \
    --timeout "${OH_TIMEOUT:-120}" --compact \
    "${mode_args[@]+"${mode_args[@]}"}" \
    "${model_args[@]+"${model_args[@]}"}" "$@" 2>"$errf")" || true

  if [ -z "$OH_REPORT" ]; then
    note "  oneharness emitted no JSON on stdout. Its stderr:"
    sed 's/^/    /' "$errf" >&2 || true
    rm -f "$errf"
    fail "oneharness produced no report for $id (is the binary the right version?)"
  fi
  rm -f "$errf"
}

# One minimal controlled turn: `run --control` drives the harness's control
# mechanism (Codex: its stdio app-server, not `exec`), so the network recorder
# sees that launch kind measured beside the exec turns and the usage probe.
#   $1 harness id
oh_controlled_turn() {
  local id="$1" marker sandbox turn status=0
  _oh_phase controlled-turn
  marker="$(oh_marker)"
  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  # --control needs a handle an `oneharness interrupt` could address; this
  # turn is never interrupted, so a throwaway one in the sandbox serves. Its
  # store is a one-letter directory: macOS's long per-user temp dir otherwise
  # pushes the control socket's path past the 104-byte sun_path limit. The
  # turn and its assertion run in a subshell, so the sandbox goes however the
  # phase ends — a skip or a failure exits that subshell, and its status this
  # helper. It runs as a job whose `wait` is tested, not the subshell itself,
  # so errexit stays in force inside it.
  (
    oh_run "$id" "$(oh_prompt "$marker")" --control --session "ohnet${RANDOM}" \
      --session-dir "$(oh_native_path "$sandbox")/s" --cwd "$(oh_native_path "$sandbox")"
    oh_assert_echoed "$id" "$marker"
  ) </dev/null &
  turn=$!
  wait "$turn" || status=$?
  rm -rf "$sandbox" || note "  could not remove the scratch directory $sandbox — delete it by hand"
  [ "$status" -eq 0 ] || exit "$status"
}

# The stored run's own account of what went wrong: its `error`, else the last
# non-blank line of the harness's stderr; empty when it reported neither.
_oh_run_said() {
  printf '%s' "$OH_REPORT" | jq -r '.results[0] | if (.error // "") != "" then .error
    else ((.stderr // "") | split("\n") | map(select(test("\\S"))) | last // "") end' 2>/dev/null |
    tr -d '\r' || true
}

# Read a field from the stored report.
oh_field() { printf '%s' "$OH_REPORT" | jq -r "$1"; }

# Pretty-print the result entry plus stdout/stderr tails on failure, so a CI log
# shows exactly what the harness did.
oh_dump() {
  note "  ── oneharness result ──"
  printf '%s' "$OH_REPORT" |
    jq '.results[0] | {harness, available, status, exit_code, duration_ms, text_source, error}' >&2 2>/dev/null ||
    printf '%s\n' "$OH_REPORT" >&2
  note "  ── harness stdout tail ──"
  oh_field '.results[0].stdout // ""' | tail -30 | sed 's/^/    /' >&2 || true
  note "  ── harness stderr tail ──"
  oh_field '.results[0].stderr // ""' | tail -20 | sed 's/^/    /' >&2 || true
}

# The shared conclusion for every harness. Given the harness id and the marker
# planted in the prompt, assert oneharness reported a clean run AND the marker
# surfaced in the harness output. Treats an uninstalled harness as a SKIP.
#
# Optional third arg: an expected `text_source`. When given, the check is
# strengthened from "marker surfaced in text-or-stdout" to "oneharness extracted
# a normalized `text` via exactly this method, and the marker is in that `text`"
# — i.e. the convenience field is proven, not just the raw-stdout fallback. Pass
# it for a harness whose extraction we guarantee (e.g. opencode → json:opencode-parts).
oh_assert_echoed() {
  local id="$1" marker="$2" expected_source="${3:-}"
  local status available exit_code source said

  status="$(oh_field '.results[0].status')"
  available="$(oh_field '.results[0].available')"

  if [ "$status" = "skipped" ] || [ "$available" != "true" ]; then
    skip "$id is not installed (oneharness reported status=$status); nothing to verify"
  fi

  exit_code="$(oh_field '.results[0].exit_code')"
  source="$(oh_field '.results[0].text_source')"

  if [ "$status" != "ok" ]; then
    # A turn the harness's own provider refused for quota is NOT this suite
    # failing — nothing about oneharness was exercised by a request that was
    # answered and declined. Checked before the failure and only for a
    # refusal in the provider's own words; every other non-`ok` still fails.
    local refusal
    refusal="$(printf '%s' "$OH_REPORT" | _oh_provider_refusal)"
    if [ -n "$refusal" ]; then
      not_run "$id: its own provider refused the turn, so nothing was exercised: $refusal"
    fi
    oh_dump
    said="$(_oh_run_said)"
    fail "$id did not run cleanly: status=$status, exit_code=$exit_code${said:+ — the run reported: $said} — read the harness stderr above, fix what it names (credentials, install, sandbox), then rerun this suite"
  fi
  note "  ok: $id ran and exited cleanly (status=ok, exit_code=0, duration=$(oh_field '.results[0].duration_ms')ms)"

  # The marker must appear in the harness's own output — its normalized text
  # or, failing that, the raw stdout. This is what makes the check meaningful:
  # exit 0 alone could be an empty turn; the marker proves the model ran.
  if printf '%s' "$OH_REPORT" | jq -e --arg m "$marker" \
    '.results[0] | ((.text // "") + "\n" + (.stdout // "")) | contains($m)' >/dev/null; then
    if [ "$source" != "null" ]; then
      note "  confirmed: marker surfaced; oneharness extracted text via '$source'"
    else
      note "  confirmed: marker surfaced in raw stdout (oneharness left text null for this format)"
    fi
  else
    oh_dump
    said="$(_oh_run_said)"
    fail "$id ran but the unique marker never surfaced — the model did not echo it back${said:+; the run reported: $said} — read the harness stdout above for what the model did instead; if it acted on its context rather than echoing, run the turn context-free (oh_echo_without_context)"
  fi

  # When the caller guarantees a normalized-text method for this harness, hold
  # extraction to it: the right `text_source`, and the marker in `.text` itself
  # (not merely in the raw stdout the previous block would also accept).
  if [ -n "$expected_source" ]; then
    if [ "$source" != "$expected_source" ]; then
      oh_dump
      fail "$id: expected text_source=$expected_source but got '$source' — normalized text extraction regressed"
    fi
    if ! printf '%s' "$OH_REPORT" | jq -e --arg m "$marker" \
      '(.results[0].text // "") | contains($m)' >/dev/null; then
      oh_dump
      fail "$id: marker is absent from the normalized .text (only surfaced via raw stdout)"
    fi
    note "  confirmed: oneharness extracted .text via '$source' and the marker is in it"
  fi

  note "PASS: $id live e2e"
}

# OpenCode also reads project AGENTS.md, global XDG config/rules and Claude
# fallback rules; isolate these for its echo while retaining the provider keys.
# The plain echo turn, started with nothing from the checkout or the machine in
# the model's context, so it passes or fails on oneharness delivering the prompt
# and extracting the reply. Run from the repository root, qwen loads every
# QWEN.md and AGENTS.md from its cwd up to the project root, plus its global
# QWEN.md and auto-memory. That came to about 10,700 tokens on macOS CI (run
# 39076207320), and gpt-4o-mini answered "I'm ready to assist you!" in place of
# the marker. So the turn starts in an empty `work/`, with HOME and qwen's home,
# runtime and memory directories set to an empty `home/` beside it. With no git
# root above it, qwen stops its upward search at HOME's parent, the sandbox
# itself. A `.git` above the sandbox would make that the project root and widen
# the search, so the helper refuses to launch. The marker assertion is
# oh_assert_echoed's, unchanged. oh_context_free_enforce holds real qwen to this.
# `--sync <toml>` first syncs that config's rules into `work/` (project scope),
# for a turn proving the real CLI accepts the synced file; the toml stays
# outside `work/`, so the turn's folder holds only the harness's own settings.
#   $1 harness id, then optionally `--sync <toml>`, then any further oh_run
#   arguments
OH_QWEN_ECHO_SYSTEM="Repeat exactly the string requested in the user message."
oh_echo_without_context() {
  local id="$1" dir up marker turn status=0 sync="" source="" native_home=""
  shift
  if [ "${1:-}" = --sync ]; then
    [ -n "${2:-}" ] || fail "oh_echo_without_context: --sync needs the oneharness.toml to sync from"
    sync="$2"
    shift 2
  fi
  local context_env=() harness_args=()
  case "$id" in
    # The echo does not need Qwen's bundled application-building workflow.
    # Override that system prompt only; still load and parse synced settings.
    qwen) harness_args=(-- --system-prompt "$OH_QWEN_ECHO_SYSTEM") ;;
    opencode) source="json:opencode-parts" ;;
    *) fail "oh_echo_without_context: no context-free launch is known for $id; name the context it loads and how to point it away first" ;;
  esac
  dir="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
    fail "$id: could not create the context-free sandbox under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
  # Every step below gives the sandbox back before it fails.
  local made="$dir"
  dir="$(cd "$dir" && pwd -P)" || {
    oh_drop_sandbox "$made"
    fail "$id: could not resolve the context-free sandbox $made to a physical path; check that ${TMPDIR:-/tmp} is readable and rerun"
  }
  up="$dir"
  while :; do
    if [ -e "$up/.git" ]; then
      oh_drop_sandbox "$dir"
      fail "$id: the context-free sandbox $dir sits inside the git checkout at $up, so $id would load that checkout's context files; set TMPDIR to a directory outside any checkout and rerun"
    fi
    [ "$up" = / ] && break
    up="$(dirname "$up")" || {
      oh_drop_sandbox "$dir"
      fail "$id: could not walk up from $up while checking the context-free sandbox $dir for a git checkout; rerun with TMPDIR set to a plain local directory"
    }
  done
  mkdir "$dir/work" "$dir/home" || {
    oh_drop_sandbox "$dir"
    fail "$id: could not create $dir/work and $dir/home in the context-free sandbox; check that ${TMPDIR:-/tmp} is writable and has free space"
  }
  if [ -n "$sync" ] && ! ONEHARNESS_NO_CONFIG='' "$(oh_bin)" sync --harness "$id" --cwd "$(oh_native_path "$dir/work")" \
    --config "$(oh_native_path "$sync")" --compact >/dev/null; then
    oh_drop_sandbox "$dir"
    fail "$id: oneharness sync of $sync into the context-free sandbox failed (its error above) — check that config's [harness.$id] rules"
  fi
  case "$id" in
    qwen)
      context_env=(
        --env "HOME=$(oh_native_path "$dir/home")"
        --env "XDG_CONFIG_HOME=$(oh_native_path "$dir/home/.config")"
        --env "QWEN_HOME=$(oh_native_path "$dir/home/.qwen")"
        --env "QWEN_RUNTIME_DIR=$(oh_native_path "$dir/home/.qwen")"
        --env "QWEN_CODE_MEMORY_BASE_DIR=$(oh_native_path "$dir/home/.qwen")"
      )
      ;;
    opencode)
      # Project AGENTS.md and global rules/config must not steer an echo probe.
      # Provider API keys stay in the inherited environment.
      # llmlint: ignore[changed_behavior_has_e2e] The live alarm proves native-path success against real OpenCode; converter failure/empty output require the cygpath double in check-opencode-context-free.sh because real cygpath cannot produce those outcomes on demand. Both stop before launch and give back the scratch directory.
      native_home="$(oh_native_path "$dir/home")" && [ -n "$native_home" ] || {
        oh_drop_sandbox "$dir"
        fail "opencode: could not convert $dir/home to a native context home; check cygpath on this host"
      }
      # llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] OpenCode is an external CLI unavailable in the hermetic gate. oh_opencode_context_free_enforce in the live suite proves real OpenCode loads project/global/Claude rules in controls and excludes them under these overrides; it fails if these environment controls drift.
      context_env=(
        --env "HOME=$native_home"
        --env "XDG_CONFIG_HOME=$native_home/.config"
        --env "XDG_DATA_HOME=$native_home/.local/share"
        --env "XDG_CACHE_HOME=$native_home/.cache"
        --env "XDG_STATE_HOME=$native_home/.local/state"
        --env "OPENCODE_CONFIG="
        --env "OPENCODE_CONFIG_DIR=$native_home/.config/opencode"
        --env "OPENCODE_CONFIG_CONTENT={}"
        --env "OPENCODE_DISABLE_CLAUDE_CODE=1"
      )
      # llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]
      ;;
  esac
  marker="$(oh_marker)"
  # In a subshell, as oh_controlled_turn does, so the sandbox goes however the
  # turn ends.
  # llmlint: ignore-block[tool_output_is_signal] This is the journey's echo turn, and these are oh_run's driving line and oh_assert_echoed's verdict, the same lines every live suite's echo turn prints: a live run is read and cited by them, and they are what the journey printed before it moved off the checkout.
  (
    oh_run "$id" "$(oh_prompt "$marker")" --cwd "$(oh_native_path "$dir/work")" "${context_env[@]}" "$@" "${harness_args[@]+"${harness_args[@]}"}"
    oh_assert_echoed "$id" "$marker" "$source"
  ) </dev/null &
  # llmlint: ignore-end[tool_output_is_signal]
  turn=$!
  wait "$turn" || status=$?
  oh_drop_sandbox "$dir"
  [ "$status" -eq 0 ] || exit "$status"
}

# Prove OpenCode's actual request excludes project/global/Claude fallback rules.
# The local endpoint stands in for the model, not the CLI being tested.
oh_opencode_context_free_enforce() {
  _oh_phase
  local real py sandbox pid="" port status=0 config canary project_line
  real="$(_oh_unshimmed opencode)" || real="$(command -v opencode)" ||
    fail "opencode: install the real CLI before running its context isolation check"
  py="$(command -v python3 || command -v python)" ||
    fail "opencode: install Python to run the local context capture endpoint"
  sandbox="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
    fail "opencode: cannot create context capture scratch space; check TMPDIR"
  mkdir -p "$sandbox/endpoint" "$sandbox/home/.config/opencode" "$sandbox/home/.claude" ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: cannot create context capture directories; check temp disk space"
  canary="ONEHARNESS-OPENCODE-CONTEXT-$RANDOM$RANDOM"
  printf 'Context canary: %s\n' "$canary" >"$sandbox/home/.config/opencode/AGENTS.md" ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: cannot write global rule canary; check temp disk space"
  printf 'Context canary: %s\n' "$canary" >"$sandbox/home/.claude/CLAUDE.md" ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: cannot write Claude fallback canary; check temp disk space"
  project_line="$(awk '{ sub(/\r$/, "") } length > 40 { print; exit }' "$OH_REPO_ROOT/AGENTS.md")" && [ -n "$project_line" ] ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: cannot read project rules; check AGENTS.md is readable and nonempty"
  local started=0
  _oh_endpoint_start chat-capture-endpoint.py "$py" "$sandbox/endpoint" "$sandbox/endpoint.log" || started=$?
  pid="$_OH_ENDPOINT_PID"
  if [ "$started" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "opencode: context endpoint failed to start (error/stack above); check Python and loopback access"
  fi
  port="$(_oh_port_in "$sandbox/endpoint/port")" ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: context endpoint wrote an invalid port; inspect chat-capture-endpoint.py"
  # llmlint: ignore[contracts_have_one_source_or_a_drift_gate] This is the external OpenCode provider configuration. oh_opencode_context_free_enforce drives real OpenCode against it in the live suite and requires captured requests plus marker extraction, so incompatible config fails that assertion instead of silently passing the hermetic gate.
  config="$(jq -cn --arg base "http://127.0.0.1:$port/v1" '{provider:{capture:{npm:"@ai-sdk/openai-compatible",name:"capture",options:{baseURL:$base,apiKey:"local-only"},models:{test:{name:"test",limit:{context:100000,output:1000}}}}}}')" ||
    _oh_stall_abort "$sandbox" "$pid" "opencode: cannot build capture provider config; check jq is installed"
  # llmlint: ignore-block[e2e_not_mocked] This records requests from the real OpenCode CLI through real oneharness. Only the model endpoint is local; the paid marker turn immediately before it proves the actual provider path.
  (
    local requests="$sandbox/endpoint/requests.txt" home checkout
    home="$(oh_native_path "$sandbox/home")" && [ -n "$home" ] ||
      fail "opencode: cannot convert control home to a native path; check cygpath"
    checkout="$(oh_native_path "$OH_REPO_ROOT")" && [ -n "$checkout" ] ||
      fail "opencode: cannot convert checkout to a native path; check cygpath"
    # Both native global rules and Claude fallback must be observed in a
    # checkout control before their absence in the isolated turn means anything.
    local fallback
    for fallback in 0 1; do
      if [ "$fallback" -ne 0 ]; then
        rm "$sandbox/home/.config/opencode/AGENTS.md" || fail "opencode: cannot remove global rules for fallback control; check temp permissions"
      fi
      rm -f "$requests" || fail "opencode: cannot clear capture requests; check temp permissions"
      OH_MODEL='' oh_run opencode "$(oh_prompt "$(oh_marker)")" --model capture/test --bin "opencode=$real" \
        --cwd "$checkout" --env "HOME=$home" \
        --env "XDG_CONFIG_HOME=$home/.config" --env "OPENCODE_CONFIG_DIR=$home/.config/opencode" \
        --env "OPENCODE_CONFIG=" --env "OPENCODE_CONFIG_CONTENT=$config" --env OPENCODE_DISABLE_CLAUDE_CODE=0
      if ! grep -qF -- "$project_line" "$requests" || ! grep -qF -- "$canary" "$requests"; then
        fail "opencode: checkout control did not send project/global rules (fallback=$fallback); inspect OpenCode rule discovery"
      fi
    done
    rm -f "$requests" || fail "opencode: cannot clear capture requests; check temp permissions"
    OH_MODEL='' HOME="$home" XDG_CONFIG_HOME="$home/.config" OPENCODE_CONFIG_DIR="$home/.config/opencode" \
      OPENCODE_CONFIG_CONTENT="$config" oh_echo_without_context opencode --model capture/test --bin "opencode=$real" --env "OPENCODE_CONFIG_CONTENT=$config"
    [ -s "$requests" ] || fail "opencode: isolated turn sent no request; inspect endpoint configuration"
    if grep -qF -- "$project_line" "$requests" || grep -qF -- "$canary" "$requests"; then
      fail "opencode: isolated turn leaked project/global/Claude rules; inspect context home overrides"
    fi
  ) </dev/null >"$sandbox/turns.log" 2>&1 &
  # llmlint: ignore-end[e2e_not_mocked]
  wait "$!" || status=$?
  if [ "$status" -ne 0 ]; then sed 's/^/    /' "$sandbox/turns.log" >&2 || true; fi
  _oh_stall_cleanup "$sandbox" "$pid"
  [ "$status" -eq 0 ] || exit "$status"
  # llmlint: ignore[tool_output_is_signal] A single verdict identifies the real-CLI isolation proof in live CI logs.
  note "PASS: opencode real CLI excludes project/global/Claude rules from the isolated echo"
}

# Live drift alarm for oh_echo_without_context, against the real harness and no
# model. qwen is pointed at scripts/chat-capture-endpoint.py on loopback, which
# records the text of every request and answers with the marker. Run from the
# checkout under a HOME whose global QWEN.md holds a canary, qwen must send both
# the checkout's AGENTS.md and the canary, or this phase proves nothing about
# discovery. Run through oh_echo_without_context, it must send neither.
#   $1 harness id
oh_context_free_enforce() {
  _oh_phase
  local id="$1" real py sandbox pid="" port canary project_line requests status=0
  # The real binary, past the measuring shim: on Linux the shim runs a launch
  # in its own network namespace, whose loopback is not the endpoint's.
  real="$(_oh_unshimmed "$id")" || real="$(command -v "$id")" ||
    skip "$id is not on PATH; install it (the live-$id workflow does) to run this phase"
  py="$(command -v python3 || command -v python)" ||
    skip "neither python3 nor python is on PATH; the capture endpoint is a Python script"
  sandbox="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
    fail "$id: could not create a scratch directory under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
  requests="$sandbox/endpoint/requests.txt"
  mkdir -p "$sandbox/endpoint" "$sandbox/ambient/.qwen" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not create the phase's directories under $sandbox; check that the host temp dir is writable"
  canary="ONEHARNESS-CANARY-$RANDOM$RANDOM"
  printf 'Context canary: %s\n' "$canary" >"$sandbox/ambient/.qwen/QWEN.md" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not write $sandbox/ambient/.qwen/QWEN.md; check that the host temp dir is writable"
  # awk reads the file itself: behind a pipe, its early exit would kill the
  # writer with SIGPIPE whenever the file outgrows the pipe (macOS's is 16 KiB).
  project_line="$(awk '{ sub(/\r$/, "") } length > 40 { print; exit }' "$OH_REPO_ROOT/AGENTS.md")" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not read $OH_REPO_ROOT/AGENTS.md, the context file the checkout turn must send"
  [ -n "$project_line" ] ||
    _oh_stall_abort "$sandbox" "$pid" "$id: $OH_REPO_ROOT/AGENTS.md has no line over 40 characters to look for; pick another project context file"
  local started_ok=0
  # llmlint: ignore-block[e2e_not_mocked] What this phase observes is the request qwen sends its model, so a recorder must stand where the model is, for the endpoint's start and both turns sent to it; the real model is driven by the paid echo turn e2e-qwen.sh runs just before, through the same oh_echo_without_context.
  _oh_endpoint_start chat-capture-endpoint.py "$py" "$sandbox/endpoint" "$sandbox/endpoint.log" || started_ok=$?
  pid="$_OH_ENDPOINT_PID"
  if [ "$started_ok" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: the capture endpoint never reported its port (its output, with the stack it hung in, is above); run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see why it cannot start"
  fi
  port="$(_oh_port_in "$sandbox/endpoint/port")" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: the capture endpoint's port file does not hold one TCP port; run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see what it wrote"
  # Both turns reach only the endpoint, with a local key, under a HOME of the
  # phase's own that the context-free one must replace with its sandbox.
  local home="$sandbox/ambient" base="http://127.0.0.1:$port/v1" key=sk-oneharness-local-only
  # The two turns' own transcript is kept, and shown only if the phase fails.
  (
    unset DASHSCOPE_API_KEY XDG_CONFIG_HOME QWEN_HOME QWEN_RUNTIME_DIR QWEN_CODE_MEMORY_BASE_DIR
    HOME="$home" OPENAI_BASE_URL="$base" OPENAI_API_KEY="$key" OPENAI_MODEL=oneharness-capture \
      oh_run "$id" "$(oh_prompt "$(oh_marker)")" --bin "$id=$real" --cwd "$(oh_native_path "$OH_REPO_ROOT")"
    if ! grep -qF -- "$project_line" "$requests" 2>/dev/null || ! grep -qF -- "$canary" "$requests"; then
      oh_dump
      fail "$id: a turn from the checkout did not send both its AGENTS.md and the global QWEN.md canary to the endpoint ($requests shows what it sent), so this phase cannot tell context-free from blind; check how this $id discovers context files and update oh_echo_without_context to match"
    fi
    rm -f "$requests" || fail "$id: could not clear $requests between the two turns; check that the host temp dir is writable"
    HOME="$home" OPENAI_BASE_URL="$base" OPENAI_API_KEY="$key" OPENAI_MODEL=oneharness-capture \
      oh_echo_without_context "$id" --bin "$id=$real"
    if [ ! -s "$requests" ]; then
      sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
      fail "$id: the context-free turn sent nothing to the endpoint, so nothing was proven about what it loads; check that oh_echo_without_context still passes the caller's environment (OPENAI_BASE_URL) and --bin through to oneharness, and read the endpoint's output above"
    fi
    grep -qF -- "$OH_QWEN_ECHO_SYSTEM" "$requests" ||
      fail "$id: the isolated request lost its echo system prompt; check Qwen's --system-prompt support"
    if grep -qF -- "$project_line" "$requests" || grep -qF -- "$canary" "$requests"; then
      fail "$id: the context-free turn still sent the checkout's AGENTS.md or the global QWEN.md canary to the model; find where this $id now discovers context and point that location into oh_echo_without_context's sandbox"
    fi
  ) </dev/null >"$sandbox/turns.log" 2>&1 &
  # llmlint: ignore-end[e2e_not_mocked]
  wait "$!" || status=$?
  if [ "$status" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/turns.log" >&2 || true
  fi
  _oh_stall_cleanup "$sandbox" "$pid"
  [ "$status" -eq 0 ] || exit "$status"
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and a phase that said nothing on success would be indistinguishable from one that never ran.
  note "PASS: $id context-free turn sends none of the checkout's or the machine's context, and a checkout turn sends both"
}

# Live drift alarm for oh_qwen_live_setup's memory-off settings, against the
# real qwen and no model: scripts/chat-capture-endpoint.py on loopback records
# what each turn sends, as in oh_context_free_enforce. Under a HOME whose
# user-global memory holds a canary, a turn without the settings must send it,
# or this phase proves nothing about recall; a turn with them must not.
#   $1 harness id
oh_memory_free_enforce() {
  _oh_phase
  local id="$1" real py sandbox pid="" port canary requests status=0
  [ -n "${QWEN_CODE_SYSTEM_SETTINGS_PATH:-}" ] ||
    fail "$id: QWEN_CODE_SYSTEM_SETTINGS_PATH is unset, so this phase has no memory-off settings to hold $id to; run oh_qwen_live_setup first"
  # The real binary, past the measuring shim, as oh_context_free_enforce says.
  real="$(_oh_unshimmed "$id")" || real="$(command -v "$id")" ||
    skip "$id is not on PATH; install it (the live-$id workflow does) to run this phase"
  py="$(command -v python3 || command -v python)" ||
    skip "neither python3 nor python is on PATH; the capture endpoint is a Python script"
  sandbox="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
    fail "$id: could not create a scratch directory under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
  requests="$sandbox/endpoint/requests.txt"
  mkdir -p "$sandbox/endpoint" "$sandbox/ambient/.qwen/memories" "$sandbox/work" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not create the phase's directories under $sandbox; check that the host temp dir is writable"
  canary="ONEHARNESS-MEMORY-$RANDOM$RANDOM"
  # The shape qwen's own extraction writes: an index line, and the memory file
  # it links, with its frontmatter.
  # llmlint: ignore-block[tests_mirror_real_usage] The phase needs a known memory under the sandbox HOME before any turn runs: qwen writes one only when its model decides, in a background extraction after a paid turn, to remember something, so letting qwen create it would make the canary's presence the model's choice. What is seeded is the files that extraction writes, in its own shape, and the turns read them through qwen's real recall path.
  {
    printf -- '- [Codename](user.md) — the user codename is %s\n' "$canary" >"$sandbox/ambient/.qwen/memories/MEMORY.md" &&
      printf -- '---\nname: Codename\ndescription: the user codename is %s\ntype: user\n---\nThe user codename is %s.\n' \
        "$canary" "$canary" >"$sandbox/ambient/.qwen/memories/user.md"
  } || _oh_stall_abort "$sandbox" "$pid" "$id: could not seed the memory canary under $sandbox/ambient/.qwen/memories; check that the host temp dir is writable"
  # llmlint: ignore-end[tests_mirror_real_usage]
  local started_ok=0
  # llmlint: ignore-block[e2e_not_mocked] What this phase observes is the request qwen sends its model, so a recorder must stand where the model is, for the endpoint's start and both turns sent to it; the real model is driven by the paid turns e2e-qwen.sh runs under the same settings.
  _oh_endpoint_start chat-capture-endpoint.py "$py" "$sandbox/endpoint" "$sandbox/endpoint.log" || started_ok=$?
  pid="$_OH_ENDPOINT_PID"
  if [ "$started_ok" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: the capture endpoint never reported its port (its output, with the stack it hung in, is above); run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see why it cannot start"
  fi
  port="$(_oh_port_in "$sandbox/endpoint/port")" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: the capture endpoint's port file does not hold one TCP port; run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see what it wrote"
  local home="$sandbox/ambient" base="http://127.0.0.1:$port/v1" key=sk-oneharness-local-only
  local work
  work="$(oh_native_path "$sandbox/work")" && [ -n "$work" ] ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not convert $sandbox/work to a native path; check cygpath on this host"
  (
    unset DASHSCOPE_API_KEY XDG_CONFIG_HOME QWEN_HOME QWEN_RUNTIME_DIR QWEN_CODE_MEMORY_BASE_DIR
    (
      unset QWEN_CODE_SYSTEM_SETTINGS_PATH
      HOME="$home" OPENAI_BASE_URL="$base" OPENAI_API_KEY="$key" OPENAI_MODEL=oneharness-capture \
        oh_run "$id" "$(oh_prompt "$(oh_marker)")" --bin "$id=$real" --cwd "$work"
    )
    local control=0
    grep -qF -- "$canary" "$requests" || control=$?
    case "$control" in
      0) ;;
      1) fail "$id: a turn with its memory on did not send the user-global memory canary to the endpoint ($requests shows what it sent), so this phase cannot tell memory-off from a qwen that no longer recalls; check where this $id now keeps its auto-memory and update oh_qwen_live_setup to match" ;;
      *) fail "$id: could not read $requests (grep exited $control, its error above), so the memory-on control proved nothing; check that the host temp dir is readable" ;;
    esac
    rm -f "$requests" || fail "$id: could not clear $requests between the two turns; check that the host temp dir is writable"
    HOME="$home" OPENAI_BASE_URL="$base" OPENAI_API_KEY="$key" OPENAI_MODEL=oneharness-capture \
      oh_run "$id" "$(oh_prompt "$(oh_marker)")" --bin "$id=$real" --cwd "$work"
    if [ ! -s "$requests" ]; then
      sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
      fail "$id: the memory-off turn sent nothing to the endpoint, so nothing was proven about what it recalls; read the endpoint's output above"
    fi
    local recalled=0
    grep -qF -- "$canary" "$requests" || recalled=$?
    case "$recalled" in
      0) fail "$id: under oh_qwen_live_setup's settings ($QWEN_CODE_SYSTEM_SETTINGS_PATH) the turn still sent the user-global memory canary to the model; find this $id's current switch for its managed auto-memory and set it in OH_QWEN_NO_MEMORY_SETTINGS" ;;
      1) ;;
      *) fail "$id: could not read $requests (grep exited $recalled), so the memory-off turn proved nothing; check that the host temp dir is readable" ;;
    esac
  ) </dev/null >"$sandbox/turns.log" 2>&1 &
  # llmlint: ignore-end[e2e_not_mocked]
  wait "$!" || status=$?
  if [ "$status" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/turns.log" >&2 || true
  fi
  _oh_stall_cleanup "$sandbox" "$pid"
  [ "$status" -eq 0 ] || exit "$status"
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and a phase that said nothing on success would be indistinguishable from one that never ran.
  note "PASS: $id under the suite's settings recalls none of its user-global memory, and a turn with memory on recalls it"
}

# A multi-line `--system` must reach claude's model request whole. On Windows
# claude is an npm `.cmd` shim that std refuses to spawn with a newline-bearing
# argument, which a one-line `--system` would never show. What proves the
# delivery is the request claude sends, not what a model chooses to say back:
# a model asked to echo a token from its system prompt once answered with a
# mangled copy of it, failing a run whose system prompt had arrived intact.
# So claude is pointed at scripts/chat-capture-endpoint.py through
# ANTHROPIC_BASE_URL with a local key, the endpoint records each request's
# `system` verbatim, and that record must hold the three lines exactly, in
# order, joined by LF. The endpoint's reply is the user prompt's marker, which
# must come back through oneharness's `json:result` extraction: the round trip.
oh_claude_multiline_system_enforce() {
  _oh_phase
  local py sandbox pid="" port marker system status=0 bin_args=()
  py="$(command -v python3 || command -v python)" ||
    skip "neither python3 nor python is on PATH; the capture endpoint is a Python script"
  # On Linux the measuring shim runs a launch in its own network namespace,
  # whose loopback is not the endpoint's, so the turn starts the real
  # executable past it; elsewhere the shim runs it directly and it stays, so
  # Windows still spawns claude the way every other turn there does.
  case "${OH_E2E_OS:-$(uname -s)}" in
    Linux*)
      local real
      real="$(_oh_unshimmed claude)" || real="$(command -v claude)" ||
        skip "claude is not on PATH; install it (the live-claude workflow does) to run this phase"
      bin_args=(--bin "claude-code=$real")
      ;;
  esac
  sandbox="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
    fail "claude-code: could not create a scratch directory under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
  mkdir -p "$sandbox/endpoint" "$sandbox/config" "$sandbox/work" ||
    _oh_stall_abort "$sandbox" "$pid" "claude-code: could not create the phase's directories under $sandbox; check that the host temp dir is writable"
  marker="$(oh_marker)"
  # Not a marker the endpoint would answer with: only the user prompt's is.
  system="$(printf 'You are a connectivity-check fixture.\nThis system prompt spans three lines.\nIts last line carries OHSYSTEM-%s%s.' "$RANDOM" "$RANDOM")"
  local started=0
  # llmlint: ignore-block[e2e_not_mocked] What this phase observes is the request the real claude sends its model, so a recorder must stand where the model is; the real model is driven by the paid echo turn e2e-claude.sh runs just before, and the long-prompt phase after it holds a system prompt's receipt to the real model.
  _oh_endpoint_start chat-capture-endpoint.py "$py" "$sandbox/endpoint" "$sandbox/endpoint.log" || started=$?
  pid="$_OH_ENDPOINT_PID"
  if [ "$started" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "claude-code: the capture endpoint never reported its port (its output, with the stack it hung in, is above); run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see why it cannot start"
  fi
  port="$(_oh_port_in "$sandbox/endpoint/port")" ||
    _oh_stall_abort "$sandbox" "$pid" "claude-code: the capture endpoint's port file does not hold one TCP port; run \`$py scripts/chat-capture-endpoint.py <an empty dir>\` by hand to see what it wrote"
  (
    local systems="$sandbox/endpoint/system.jsonl"
    # The local key is the only credential: an OAuth token would outrank it,
    # and a config dir of the phase's own keeps the machine's settings out.
    unset CLAUDE_CODE_OAUTH_TOKEN ANTHROPIC_AUTH_TOKEN
    ANTHROPIC_BASE_URL="http://127.0.0.1:$port" ANTHROPIC_API_KEY=sk-oneharness-local-only \
      CLAUDE_CONFIG_DIR="$(oh_native_path "$sandbox/config")" CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
      oh_run claude-code "$(oh_prompt "$marker")" --system "$system" \
      --cwd "$(oh_native_path "$sandbox/work")" "${bin_args[@]+"${bin_args[@]}"}"
    oh_assert_echoed claude-code "$marker" json:result
    if [ ! -s "$systems" ]; then
      sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
      fail "claude-code sent no Messages request to the capture endpoint, so nothing was proven about its system prompt; check that claude still honors ANTHROPIC_BASE_URL and read the endpoint's output above"
    fi
    if ! jq -e -s --arg want "$system" 'any(.[].system[]; contains($want))' "$systems" >/dev/null; then
      note "  ── the tail of the system prompt claude sent, where --system lands ──"
      jq -r '.system[-1] // "(none)"' "$systems" | tail -n 5 | sed 's/^/    /' >&2 || true
      fail "claude-code: the three-line --system did not reach the model request intact (what arrived is above); check how oneharness delivers --system to claude (--append-system-prompt-file) and whether its line breaks survive"
    fi
  ) </dev/null >"$sandbox/turn.log" 2>&1 &
  # llmlint: ignore-end[e2e_not_mocked]
  wait "$!" || status=$?
  # A skip exits its subshell 0: say it, rather than a PASS nothing earned.
  local skipped=""
  skipped="$(grep -m1 '^SKIP: ' "$sandbox/turn.log" 2>/dev/null)" || skipped=""
  if [ "$status" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/turn.log" >&2 || true
  fi
  _oh_stall_cleanup "$sandbox" "$pid"
  [ "$status" -eq 0 ] || exit "$status"
  if [ -n "$skipped" ]; then
    printf '%s\n' "$skipped" >&2
    return 0
  fi
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line.
  note "PASS: claude-code delivered a three-line --system to its model request intact, and the reply round-tripped"
}

# Remove a scratch sandbox. A removal that fails names the path so it can be
# deleted by hand; it does not mask the verdict of the turn that used it.
oh_drop_sandbox() {
  rm -rf "$1" || note "  could not remove the scratch directory $1; delete it by hand (rm -rf '$1')"
}

_oh_long_prompt_abort() {
  local sandbox="$1" id="$2"
  shift 2
  oh_drop_sandbox "$sandbox"
  fail "$*; correct the reported I/O or delivery error, then rerun just live-${id%-code}"
}

# Exercise both user and system receipt in ordinary, resumed, batch, controlled
# and structured turns. Forced invalid-first retries are deterministic mock
# coverage: live structured output proves retry capability only if a retry occurs.
# Qwen's receipt is read from the model request it records itself
# (--openai-logging-dir), not from its reply: a delivered turn has been answered
# "reference_a reference_b" and {"system":"reference_b"}, labels instead of the
# values, so a reply-echo verdict flipped from run to run on the same delivery.
# OpenCode's receipt is read from its own record of the turn: the session it
# stores (`opencode export`), or for a controlled turn the prompt its server
# announces admitting (`session.next.prompt.admitted`). A delivered batch turn once
# answered "I won't extract and return those reference values" while its
# sibling restated both, so the reply decided a verdict delivery had not.
# Crush/Copilot need OH_LONG_RESUME because their reports expose no session id.
# Unsupported/unreachable live cases are explicitly not-run, never a pass.
#   $1 harness id; $2.. extra run arguments
oh_long_prompt_enforce() {
  _oh_phase
  local id="$1"
  shift
  local bin sandbox pfile sfile marker smarker second pad spad caps journey resume name user_marker not_run=""
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: just build-release)"
  caps="$(ONEHARNESS_NO_CONFIG=1 "$bin" list --compact | jq -ce --arg id "$id" '.harnesses[] | select(.id == $id)')" || fail "$id: cannot read delivery capabilities; run oneharness list --compact and check the registry id and jq installation"
  sandbox="$(oh_socket_sandbox)" || fail "$id: cannot create scratch space under ${TMPDIR:-/tmp}; check free disk space and directory permissions, then rerun just live-${id%-code}"
  local made="$sandbox"
  sandbox="$(oh_native_path "$sandbox")" && [ -n "$sandbox" ] || _oh_long_prompt_abort "$made" "$id" "cannot convert scratch path $made; check cygpath on Windows"
  mkdir -p "$sandbox/work" || _oh_long_prompt_abort "$sandbox" "$id" "cannot create $sandbox/work; check directory permissions"
  git init -q "$sandbox/work" || _oh_long_prompt_abort "$sandbox" "$id" "cannot initialize $sandbox/work; check git installation and its error above"
  pfile="$sandbox/user.txt"
  sfile="$sandbox/system.txt"
  marker="$(oh_marker)"
  smarker="SYSTEM$(oh_marker)"
  second="SECOND$(oh_marker)"
  # The user file alone must pass Linux's 128 KiB per-argument limit, yet the
  # whole turn must fit a 200k-token prompt budget: a run of one character is
  # about a token per byte to Claude (copilot >= 1.0.107 refuses 183 KB of it
  # at ~209k tokens), a repeated common word about a token per four bytes.
  pad="$(awk 'BEGIN { for (i = 0; i < 35840; i++) printf "the " }')" || _oh_long_prompt_abort "$sandbox" "$id" "cannot generate user padding; check awk"
  spad="$(awk 'BEGIN { for (i = 0; i < 10000; i++) printf "the " }')" || _oh_long_prompt_abort "$sandbox" "$id" "cannot generate system padding; check awk"
  # Both batch turns ask the same question; only their user marker differs.
  # Describe the filler so the echo request remains clear after a long prefix.
  for user_marker in "$marker" "$second"; do
    local target="$pfile"
    [ "$user_marker" = "$marker" ] || target="$sandbox/second.txt"
    printf 'The following repeated words are inert test filler.\n%s\n\nReturn the two reference values separated by a space: reference_a is %s and the value labeled reference_b in the reference data.' "$pad" "$user_marker" >"$target" || _oh_long_prompt_abort "$sandbox" "$id" "cannot write $target; check disk space and permissions"
  done
  printf 'The following repeated words are inert test filler.\n%s\n\nReference data: reference_b = %s.' "$spad" "$smarker" >"$sfile" || _oh_long_prompt_abort "$sandbox" "$id" "cannot write $sfile; check disk space and permissions"
  printf '%s' '{"type":"object","required":["user","system"],"properties":{"user":{"type":"string"},"system":{"type":"string"}}}' >"$sandbox/schema.json" || _oh_long_prompt_abort "$sandbox" "$id" "cannot write $sandbox/schema.json; check disk space and permissions"
  local model_args=() route_args=() request_args=() verified=() request_log
  # A harness listed here proves receipt from its recorded request; the others,
  # with no such record, still need the markers back in their reply.
  local evidence=false exporter=""
  case "$id" in
    qwen) evidence=true ;;
    opencode)
      evidence=true
      # The real CLI past the measuring shim: an export reads only local state.
      exporter="$(_oh_unshimmed opencode)" || exporter="$(command -v opencode)" ||
        _oh_long_prompt_abort "$sandbox" "$id" "opencode is not on PATH, so the sessions it stored cannot be exported; install it (npm install -g opencode-ai)"
      ;;
  esac
  [ -z "${OH_MODEL:-}" ] || model_args+=(--model "$OH_MODEL")
  resume="${OH_LONG_RESUME:-}"
  name="ohlong${RANDOM}${RANDOM}"
  for journey in ordinary resumed batch control structured; do
    route_args=()
    case "$journey" in
      ordinary)
        [ "$id" != goose ] || route_args+=(-- --name "$name")
        ;;
      resumed)
        if [ -z "$resume" ]; then
          not_run+="; NOT-RUN: $id resumed long-input receipt: no session handle; supply OH_LONG_RESUME"
          continue
        fi
        route_args+=(--resume "$resume")
        ;;
      # Exact per-turn isolation is proven at the child boundary in cli.rs.
      # Qwen can echo the first marker twice despite receiving isolated turns;
      # its recorded requests, not its replies, must carry each user marker.
      batch) route_args+=(--prompt-file "$sandbox/second.txt" --batch-strategy speed) ;;
      control)
        if ! printf '%s' "$caps" | jq -e '.control != null' >/dev/null; then
          not_run+="; NOT-RUN: $id control long-input receipt: registry declares no control route"
          continue
        fi
        case $(uname -s) in
          MINGW* | MSYS* | CYGWIN*)
            not_run+="; NOT-RUN: $id control long-input receipt: control transport unavailable on Windows"
            continue
            ;;
        esac
        route_args+=(--control --session "$name-control" --session-dir "$sandbox/sessions")
        ;;
      structured)
        # The user value is quoted in the prompt, so it must come back exact.
        # The system value is only described ("the value labeled reference_b"),
        # and a correct answer may restate its line, e.g. "reference_b = <marker>.":
        # the marker is a fresh nonce that exists only in the system file, so a
        # bounded match on it proves delivery as strictly as equality does.
        # Qwen's verdict reads its recorded request instead (see above).
        printf 'The following repeated words are inert test filler.\n%s\n\nReturn a JSON object with user equal to %s and system equal to the value labeled reference_b in the reference data.' "$pad" "$marker" >"$pfile" || _oh_long_prompt_abort "$sandbox" "$id" "cannot write $pfile; check disk space and permissions"
        route_args+=(--schema "$sandbox/schema.json" --schema-max-retries 1)
        ;;
    esac
    request_args=()
    request_log="$sandbox/requests/$journey"
    if [ "$id" = qwen ]; then
      request_args+=(-- --openai-logging --openai-logging-dir "$request_log")
    fi
    OH_REPORT="$(ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" --prompt-file "$pfile" --system-file "$sfile" \
      --cwd "$sandbox/work" --mode bypass --timeout "${OH_LONG_TIMEOUT:-300}" --compact \
      "${model_args[@]+"${model_args[@]}"}" "${route_args[@]+"${route_args[@]}"}" "$@" \
      "${request_args[@]+"${request_args[@]}"}" 2>"$sandbox/stderr")" || true
    if [ -z "$OH_REPORT" ]; then
      cat "$sandbox/stderr" >&2 || note "cannot read $sandbox/stderr; check its permissions before rerunning"
      _oh_long_prompt_abort "$sandbox" "$id" "$id/$journey: no report was emitted; inspect the CLI error above"
    fi
    # The text of every system/user message qwen sent the model, one per request.
    printf '[]' >"$sandbox/requests.json" || _oh_long_prompt_abort "$sandbox" "$id" "cannot write $sandbox/requests.json; check disk space and permissions"
    if [ "$id" = qwen ] && [ -d "$request_log" ]; then
      # llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Qwen owns this log shape (its --openai-logging-dir record: request.messages[].content as a string or text parts), and this phase runs against real qwen in `just live-qwen`, which is its drift alarm: a changed shape leaves no marker found, failing the journey closed, never passing it.
      find "$request_log" -name 'openai-*.json' -exec jq -s '
        [.[] | [.request.messages[]? | select(.role == "system" or .role == "user") | .content |
          if type == "string" then . else ([.[]? | .text? // empty] | join("\n")) end] | join("\n")]
      ' {} + >"$sandbox/requests.json" || _oh_long_prompt_abort "$sandbox" "$id" "$id/$journey: cannot read the request log under $request_log; inspect the jq error above and the --openai-logging-dir file shape"
    fi
    if [ -n "$exporter" ]; then
      _oh_opencode_sent "$exporter" "$sandbox" "$journey" >"$sandbox/requests.json" ||
        _oh_long_prompt_abort "$sandbox" "$id" "$id/$journey: cannot export the sessions this turn stored (the error is above); run \`opencode export <session_id>\` from $sandbox/work by hand"
    fi
    if ! printf '%s' "$OH_REPORT" | jq -e --arg m "$marker" --arg s "$smarker" --arg second "$second" --arg journey "$journey" \
      --argjson evidence "$evidence" --slurpfile requests "$sandbox/requests.json" '
      def hasmarker($value): test("(^|[^A-Za-z0-9-])" + $value + "([^A-Za-z0-9-]|$)");
      def require($condition; $problem): if $condition then . else error($problem) end;
      def reply: .text // .stdout // "";
      def sent($user): any($requests[0][]; hasmarker($user) and hasmarker($s));
      require((.results | length) == (if $journey == "batch" then 2 else 1 end); "unexpected result count for " + $journey) |
      require(all(.results[]; .status == "ok"); "harness status is not ok: " + ([.results[].status] | join(","))) |
      require(all(.results[].command[]; (contains($m) or contains($s) or contains($second)) | not); "prompt/system text leaked into child argv") |
      if $evidence then
        require(($requests[0] | length) > 0; "no model request recorded for this turn") |
        require(any($requests[0][]; hasmarker($s)); "system marker missing from every recorded model request") |
        require(sent($m); "no recorded model request carries both the user and the system marker") |
        require($journey != "batch" or sent($second); "no recorded model request carries both the second batch user marker and the system marker") |
        require($journey != "structured" or all(.results[]; .schema_valid == true and (.structured.user | type) == "string" and (.structured.system | type) == "string"); "structured schema validation failed")
      else
        require(all(.results[]; reply | hasmarker($s)); "system marker missing from a reply") |
        require(all(.results[]; reply | hasmarker($m) or ($journey == "batch" and hasmarker($second))); "user marker missing from a reply") |
        require(any(.results[]; reply | hasmarker($m)); "first user marker missing") |
        require(if $journey == "structured" then all(.results[]; .schema_valid == true and .structured.user == $m and (.structured.system | type) == "string" and (.structured.system | hasmarker($s))) else true end; "structured markers or schema validation failed") |
        require(if $journey == "batch" then any(.results[]; reply | hasmarker($second)) else true end; "second batch marker missing")
      end |
      true' >/dev/null; then
      # oh_dump shows only result[0]; a batch failure may belong to result[1].
      printf '%s' "$OH_REPORT" | jq '.results | to_entries[] | {result_index: .key, harness: .value.harness, status: .value.status, text: .value.text, stdout: .value.stdout, stderr: .value.stderr}' >&2 ||
        note "cannot decode all results; inspect the report and jq error above"
      oh_dump
      cat "$sandbox/stderr" >&2 || note "cannot read $sandbox/stderr; check its permissions before rerunning"
      _oh_long_prompt_abort "$sandbox" "$id" "$id/$journey: prompt/system receipt or off-argv delivery failed (the jq error above identifies the condition); inspect harness stdout/stderr and the registry delivery flags"
    fi
    if [ "$journey" = ordinary ]; then
      if [ "$id" = goose ]; then
        resume="$name"
      elif [ -z "$resume" ]; then
        resume="$(printf '%s' "$OH_REPORT" | jq -r '.results[0].session_id // empty')" || _oh_long_prompt_abort "$sandbox" "$id" "cannot extract session_id; inspect the jq error and report schema before retrying resume"
      fi
    fi
    verified+=("$journey")
  done
  oh_drop_sandbox "$sandbox"
  note "PASS: $id receipt in [${verified[*]}]$not_run"
}

# What opencode put before its model on each of $OH_REPORT's turns, as a JSON
# array of strings, read from opencode's own record. A controlled turn's is the
# prompt its server announces admitting on the event stream the report keeps;
# `opencode export` does not see a session that server holds. Any other turn's
# is the last user message of the session its result names, exported from the
# turn's checkout, whose project owns it. A turn with no record adds nothing,
# so its markers are missing and the verdict fails closed.
#   $1 opencode executable; $2 the phase's sandbox; $3 the journey
_oh_opencode_sent() {
  local exporter="$1" sandbox="$2" journey="$3" sid
  : >"$sandbox/sent.jsonl" || return 1
  if [ "$journey" = control ]; then
    # llmlint: ignore[contracts_have_one_source_or_a_drift_gate] OpenCode owns this event shape (session.next.prompt.admitted's data.prompt.text), and this phase runs against real opencode in `just live-opencode`, which is its drift alarm: a changed shape leaves no marker found, failing the journey closed, never passing it.
    printf '%s' "$OH_REPORT" | jq -c '.results[].stdout // "" | split("\n")[] | fromjson? |
      select(.type? == "session.next.prompt.admitted") | .data.prompt.text? // empty' >"$sandbox/sent.jsonl" || return 1
    jq -s . "$sandbox/sent.jsonl"
    return
  fi
  # Only opencode's own id shape is run as an argument; anything else is no
  # session, so its turn adds nothing and fails closed.
  printf '%s' "$OH_REPORT" | jq -r '.results[].session_id // empty | select(test("^ses_[A-Za-z0-9]+$"))' >"$sandbox/sids" || return 1
  # A read loop, not mapfile: macOS's system bash is 3.2.
  while IFS= read -r sid; do
    # llmlint: ignore[contracts_have_one_source_or_a_drift_gate] OpenCode owns this export shape (messages[].info.role, messages[].parts[] of type text), and this phase runs against real opencode in `just live-opencode`, which is its drift alarm: a changed shape leaves no marker found, failing the journey closed, never passing it.
    # To a file, not a pipe: opencode exits before a pipe drains, cutting a
    # long session's JSON off at the pipe's buffer.
    if ! (cd "$sandbox/work" && "$exporter" export "$sid") </dev/null >"$sandbox/export.json" 2>"$sandbox/export.err" ||
      ! jq -c '[.messages[]? | select(.info.role == "user")] | last |
        [.parts[]? | select(.type == "text") | .text] | join("\n")' "$sandbox/export.json" >>"$sandbox/sent.jsonl"; then
      cat "$sandbox/export.err" >&2 || true
      return 1
    fi
  done <"$sandbox/sids" || return 1
  jq -s . "$sandbox/sent.jsonl"
}

# --- usage / cache-token reporting -------------------------------------------

# Live proof that oneharness surfaces provider prompt-cache counts in the
# normalized `usage` — the drift alarm for cache-token extraction against the
# REAL harness output shape (the hermetic suite can only mock the JSON). Only
# Claude Code and OpenCode report cache counts today (see the README `usage`
# field docs); call this only for those two.
#
# Provider prompt caching keys on the byte-exact request *prefix* (tools +
# system) the harness assembles, which is identical across two runs with the
# same model — the user message comes after the cache breakpoint, so it may
# differ. So a first "warm" run writes that prefix into the provider cache, and a
# second run (well within the ~5-min TTL) reads it back. We assert the second run
# reports cache_read_tokens > 0: the only end-to-end proof the count is real and
# lifted from the live harness's own usage block, not a mock.
#   $1 harness id
oh_cache_assert() {
  _oh_phase
  local id="$1"
  local status write1 read1 read2

  note "  cache[warm]: a first run writes the cacheable tools+system prefix"
  oh_run "$id" "$(oh_prompt "$(oh_marker)")"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ] || [ "$(oh_field '.results[0].available')" != "true" ]; then
    skip "$id is not installed (oneharness reported status=$status); nothing to verify"
  fi
  [ "$status" = "ok" ] || {
    oh_dump
    fail "$id: cache warm-up run did not complete (status=$status)"
  }
  write1="$(oh_field '.results[0].usage.cache_write_tokens // 0')"
  read1="$(oh_field '.results[0].usage.cache_read_tokens // 0')"
  note "  warm run usage: cache_write_tokens=$write1 cache_read_tokens=$read1"

  note "  cache[read]: a second run with the same prefix must read it back"
  oh_run "$id" "$(oh_prompt "$(oh_marker)")"
  status="$(oh_field '.results[0].status')"
  [ "$status" = "ok" ] || {
    oh_dump
    fail "$id: cache-read run did not complete (status=$status)"
  }
  read2="$(oh_field '.results[0].usage.cache_read_tokens // 0')"
  note "  second run usage: cache_read_tokens=$read2 input_tokens=$(oh_field '.results[0].usage.input_tokens // "null"')"

  if [ "${read2:-0}" -gt 0 ] 2>/dev/null; then
    note "PASS: $id surfaced cache_read_tokens ($read2) on the cached second run"
  else
    oh_dump
    note "  usage: $(printf '%s' "$OH_REPORT" | jq -c '.results[0].usage')"
    fail "$id: the second run reported no cache_read_tokens (> 0) — either provider caching did not land (prefix unstable, under the cache-size threshold, or cold beyond the TTL) or oneharness's cache-token extraction drifted from the live shape"
  fi
}

# Live proof that the zero-turn `usage` probe still gets an ANSWER out of the
# real harness — the drift alarm for the probe's *exchange*, which the hermetic
# suite can only mock. Call it for every harness whose `usage` support is a probe
# (see the README support matrix); a harness that reports no headroom at all has
# nothing to drift.
#
# What is asserted is that the harness answered, not what it answered: CI
# authenticates with an API key, where the honest reading is `unavailable` with a
# reason, while a subscription box reports `available` windows. Both are the
# harness replying. `unknown` is the failure — it means oneharness asked and got
# nothing back.
#   $1 harness id
oh_usage_enforce() {
  local id="$1" bin report state reason detail credits errf rc catalog_state native_state catalog_warning grep_rc
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  # The probe starts `codex app-server --stdio`; its phase is what tells it
  # apart from a controlled turn's app-server in the telemetry.
  _oh_phase usage-probe
  _oh_expect "$id" app-server
  errf="$(mktemp)" || fail "could not create a scratch file for oneharness's stderr — check that the host temp dir is writable"
  # A state directory of its own, so a codex probe always starts from no shared
  # model catalog and its refresh runs against the real harness: that refresh
  # reading Codex's models_cache.json is what this phase holds to real Codex.
  catalog_state="$(mktemp -d)" || fail "could not create a scratch state directory — check that the host temp dir is writable"
  native_state="$(oh_native_path "$catalog_state")" || fail "could not convert the scratch state directory $catalog_state to a native path — check that cygpath works on this host"
  report="$(ONEHARNESS_NO_CONFIG=1 XDG_STATE_HOME="$native_state" LOCALAPPDATA="$native_state" \
    "$bin" usage --harness "$id" --timeout "${OH_TIMEOUT:-120}" --compact 2>"$errf")" && rc=0 || rc=$?
  rm -rf "$catalog_state" || fail "could not remove the scratch state directory $catalog_state — check its permissions with ls -la, then delete it by hand"
  # grep's 1 is "no warning"; anything above it is a read that failed.
  catalog_warning="$(grep -m 1 'shared Codex model catalog could not be refreshed' "$errf")" && grep_rc=0 || grep_rc=$?
  [ "$grep_rc" -le 1 ] || fail "could not read oneharness's stderr from $errf (grep exited $grep_rc) — check the host temp dir"
  if [ -n "$catalog_warning" ]; then
    rm -f "$errf" || fail "could not remove the scratch file $errf — check its permissions with ls -la, then delete it by hand"
    note "  oneharness warned: $catalog_warning"
    note "  Next, in order:"
    note "    1. Read what real Codex wrote: CODEX_HOME's models_cache.json must carry"
    note "       fetched_at (RFC 3339), client_version (the \`codex --version\` number)"
    note "       and a non-empty models array; read_codex_cache"
    note "       (crates/oneharness-core/src/domain/model_catalog.rs) reads exactly those."
    note "    2. If a field moved, update read_codex_cache and the mock's cache"
    note "       (codex_model_catalog in tests/support/mock_harness.rs), then re-run:"
    note "         just live-$id"
    fail "$id: the shared model catalog refresh failed against the real harness"
  fi
  if [ -z "$report" ]; then
    note "  oneharness exited $rc and emitted no JSON on stdout. Its stderr:"
    sed 's/^/    /' "$errf" >&2 || true
    rm -f "$errf"
    note "  Next, in order:"
    note "    1. Exit 2 is a usage/config error in the call above, not a harness fault:"
    note "       read the stderr line, then fix the flags in oh_usage_enforce"
    note "       (scripts/e2e-lib.sh) and re-run:"
    note "         just live-$id"
    note "    2. Any other non-zero exit is oneharness aborting mid-probe, which its"
    note "       contract forbids — a missing binary, an unauthenticated harness, and a"
    note "       timeout are all meant to come back as an identity. File it against the"
    note "       probe (crates/oneharness-core/src/io/usage.rs) and its containment"
    note "       (probe_all in src/commands/usage.rs)."
    note "    3. Exit 0 with empty stdout means the report stopped reaching stdout —"
    note "       diagnostics belong on stderr and the report on stdout. Check print_json"
    note "       in src/commands/usage.rs, then rebuild and re-run:"
    note "         just build-release && just live-$id"
    fail "$id: 'oneharness usage' produced no report"
  fi
  rm -f "$errf"

  state="$(printf '%s' "$report" | jq -r '.identities[0].availability.state')"
  reason="$(printf '%s' "$report" | jq -r '
        .identities[0].availability.reason as $r
        | if ($r | type) == "object" then ($r.kind // "") else ($r // "") end')"
  # A Windows jq ends its lines CRLF and command substitution removes only the
  # trailing newline, so the carriage returns are dropped before matching.
  state="${state//$'\r'/}"
  reason="${reason//$'\r'/}"
  case "$state:$reason" in
    available:*)
      detail="headroom $(printf '%s' "$report" |
        jq -r '[.identities[0].availability.windows[]
                    | "\(.id) \(.usage.used_percent // .usage.kind)"] | join(", ")')"
      detail="${detail//$'\r'/}"
      ;;
    unavailable:*) detail="unavailable ($reason)" ;;
    unknown:binary_missing)
      skip "$id is not installed (oneharness reported binary_missing); nothing to probe"
      ;;
    *)
      note "  report: $report"
      note "  Next, in order:"
      note "    1. Replay the probe and read the harness's own errors:"
      note "         ONEHARNESS_NO_CONFIG=1 $bin usage --harness $id --timeout ${OH_TIMEOUT:-120} --format text"
      note "       An auth or plan error there is the account, not a drift."
      note "    2. Send $id's recorded request lines (docs/harness-usage.md) to the CLI by"
      note "       hand twice: once holding stdin open past the last request, once closing"
      note "       it straight away. Answered only when held open means the probe must wait"
      note "       for it — give $id StdinAfterRequests::HoldUntilAnswered in"
      note "       crates/oneharness-core/src/io/usage.rs."
      note "    3. Answered in an unrecognized shape means the payload moved: update $id's"
      note "       parser and its drift guard in crates/oneharness-core/src/domain/usage.rs"
      note "       (record the new payload in docs/harness-usage.md), then re-run:"
      note "         just live-$id"
      fail "$id: the usage probe got no answer out of the harness (state=$state, reason=$reason)"
      ;;
  esac
  # Every identity carries its reset credits, always serialized, so an absent
  # field is a report this phase cannot trust and `unreadable` is the harness's
  # credits summary drifting out from under the parser. A summary this phase
  # cannot validate is reported as `<malformed>` with jq's reason. A Windows jq
  # ends its lines CRLF and command substitution removes only the trailing
  # newline, so every carriage return is dropped before the line is matched.
  credits="$(printf '%s' "$report" |
    jq -r "$OH_USAGE_CREDITS_JQ"' .identities[0] | credits_line' 2>&1)" ||
    credits="<malformed> ${credits#jq: error (at <stdin>:0): }"
  credits="${credits//$'\r'/}"
  case "$credits" in
    "<absent>" | "unknown unreadable"* | "<malformed>"*)
      note "  report: $report"
      note "  Next, in order:"
      note "    1. <absent> or <malformed> means the report's reset_credits field is"
      note "       missing or off-contract: every identity must carry a valid one"
      note "       (ResetCredits in crates/oneharness-core/src/domain/usage.rs)."
      note "    2. unreadable means $id's credits summary no longer parses. Regenerate the"
      note "       schema snapshot (scripts/check-codex-usage-schema.sh), update the parser"
      note "       (codex_reset_credits in crates/oneharness-core/src/domain/usage.rs), and"
      note "       record the new shape in docs/harness-usage.md, then re-run:"
      note "         just live-$id"
      fail "$id: the usage report's reset credits are not readable (reset_credits=$credits)"
      ;;
  esac
  # The reading itself is the evidence, and this log is its only record: a live
  # phase that passed silently is indistinguishable from one that never ran.
  note "PASS: $id answered its usage probe — $detail; reset credits $credits"
}

# How long the session-start work this phase registers takes, and the margin it
# is judged by. Long enough that a probe waiting it out cannot be mistaken for a
# slow machine, and short enough to stay affordable in a lane that pays wall
# clock rather than tokens.
OH_USAGE_HOOK_SECS=20
OH_USAGE_HOOK_MARGIN=10

# The clock that phase times its probes by, in whole seconds. A function so the
# hermetic check can substitute one a loaded machine cannot advance.
_oh_usage_now() { printf '%s\n' "$SECONDS"; }

# The usage output contract, as much of it as this phase has to decide from.
# Both lists are restatements of Rust, so both are held against the generated
# `usage_report` schema by scripts/check-usage-enforce.sh — a state or a property
# added to `UsageAvailability` / `UsageIdentity` fails there, inside `just check`,
# rather than months later in a lane that runs on demand.
#
# The split between them is this phase's own judgement and not the contract's:
# `available` and `unavailable` are both the harness ANSWERING (an API-key box
# affirmatively reports no plan headroom), and only `unknown` means nothing was
# learned — which has no duration worth comparing.
OH_USAGE_ANSWERED_STATES="available unavailable"
OH_USAGE_SILENT_STATES="unknown"

# The `reset_credits` contract as much as this phase validates it, each list a
# restatement of Rust held against the generated `usage_report` schema by
# scripts/check-usage-enforce.sh: the `ResetCreditsUnknown` kinds, and a
# `ResetCredit` row's required and optional properties — every one a string.
OH_USAGE_CREDITS_UNKNOWN_KINDS="no_reader no_answer not_reported unreadable"
OH_USAGE_CREDIT_REQUIRED_FIELDS="id status reset_type granted_at"
OH_USAGE_CREDIT_OPTIONAL_FIELDS="expires_at title description"
# The row fields that are `UtcInstant`s, held to its canonical RFC 3339 spelling
# by `is_utc_instant`: the shape by regex and every field's range, February 30
# included, by jq arithmetic. Not `fromdateiso8601`, which goes through the
# platform's C time functions and refuses `9999-12-31T23:59:59Z` on Windows.
# tests/fixtures/utc-instant-matrix.json holds this to the Rust parser.
OH_USAGE_CREDIT_INSTANT_FIELDS="granted_at expires_at"
# `available_count` is a u64. jq holds numbers as doubles but (from 1.7) keeps
# a literal's spelling, so the count is validated as decimal text, not by value.
OH_USAGE_CREDITS_COUNT_MAX=18446744073709551615

# jq definitions validating one identity's `reset_credits` and rendering it as
# the line this phase logs; anything off-contract is a jq error naming the
# field. The lists above are spliced in, so callers pass no arguments.
# shellcheck disable=SC2016 # The double-quoted head expands $OH_USAGE_* in the shell on purpose; the single-quoted jq body's `$` names are jq variables that must reach jq unexpanded.
OH_USAGE_CREDITS_JQ="
    def credit_kinds: \"$OH_USAGE_CREDITS_UNKNOWN_KINDS\" | split(\" \");
    def credit_required: \"$OH_USAGE_CREDIT_REQUIRED_FIELDS\" | split(\" \");
    def credit_optional: \"$OH_USAGE_CREDIT_OPTIONAL_FIELDS\" | split(\" \");
    def credit_instants: \"$OH_USAGE_CREDIT_INSTANT_FIELDS\" | split(\" \");
    def credit_count_max: \"$OH_USAGE_CREDITS_COUNT_MAX\";"'
    def is_utc_instant:
        (capture("^(?<y>[0-9]{4})-(?<mo>[0-9]{2})-(?<d>[0-9]{2})T(?<h>[0-9]{2}):(?<mi>[0-9]{2}):(?<s>[0-9]{2})Z$")
         | map_values(tonumber)) as $n
        | ($n.y % 4 == 0 and ($n.y % 100 != 0 or $n.y % 400 == 0)) as $leap
        | [31, (if $leap then 29 else 28 end), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] as $days
        | $n.mo >= 1 and $n.mo <= 12 and $n.d >= 1 and $n.d <= $days[$n.mo - 1]
          and $n.h <= 23 and $n.mi <= 59 and $n.s <= 59;
    def credit_row($at):
        if type != "object" then error("reset_credits.credits[\($at)] is \(type), not object")
        else . as $row
        | ((keys - credit_required - credit_optional) as $extra
           | if ($extra | length) > 0
             then error("reset_credits.credits[\($at)] carries unknown field(s): \($extra | join(", "))")
             else . end)
        | (credit_required[] as $f
           | if ($row | has($f) | not)
             then error("reset_credits.credits[\($at)] has no \($f)")
             elif ($row[$f] | type) != "string"
             then error("reset_credits.credits[\($at)].\($f) is \($row[$f] | type), not string")
             else empty end),
          (credit_optional[] as $f
           | if ($row | has($f) | not) or ($row[$f] | type) == "string" or $row[$f] == null
             then empty
             else error("reset_credits.credits[\($at)].\($f) is \($row[$f] | type), not string") end),
          (credit_instants[] as $f
           | if ($row[$f] | type) != "string" then empty
             elif [$row[$f] | is_utc_instant] == [true] then empty
             else error("reset_credits.credits[\($at)].\($f) is \($row[$f] | tojson), not a UTC instant") end),
          $row
        end;
    def is_u64:
        type == "number"
        and (tojson | test("^(0|[1-9][0-9]*)$"))
        and (tojson | length < (credit_count_max | length)
             or (length == (credit_count_max | length) and . <= credit_count_max));
    def credits_line:
        if has("reset_credits") | not then "<absent>"
        else .reset_credits as $c
        | if ($c | type) != "object" then error("reset_credits is \($c | type), not object")
          elif $c.state == "reported" then
              ($c.available_count) as $n
              | if ($n | is_u64 | not)
                then error("reset_credits.available_count is \($n | tojson), not a u64")
                elif ($c.credits | type) == "null" then "reported \($n | tojson) (count only)"
                elif ($c.credits | type) == "array"
                then ([range(0; $c.credits | length) as $at | $c.credits[$at] | credit_row($at)]
                      | length) as $rows
                     | "reported \($n | tojson) (\($rows) listed)"
                else error("reset_credits.credits is \($c.credits | type), not array") end
          elif $c.state == "unknown" then
              if ($c.reason | type) != "object"
              then error("reset_credits.reason is \($c.reason | type), not object")
              elif ($c.reason.kind | IN(credit_kinds[]) | not)
              then error("reset_credits.reason.kind \($c.reason.kind | tojson) is not one this phase knows")
              elif $c.reason.kind != "unreadable" then "unknown \($c.reason.kind)"
              elif ($c.reason.message | type) != "string"
              then error("reset_credits.reason.message is \($c.reason.message | type), not string")
              else "unknown unreadable: \($c.reason.message)" end
          else error("reset_credits.state \($c.state | tojson) is not one this phase knows") end
        end;'

# Every property `UsageIdentity` declares. The equivalence key covers all of
# them, and refuses a report carrying one it does not know, so a field added to
# the identity cannot slip past the comparison as "the same attribution".
OH_USAGE_IDENTITY_FIELDS=(auth_mode availability harness plan reset_credits selector variant)

# Live proof that the zero-turn `usage` probe's answer does not depend on WHERE
# it runs — the drift alarm for `--setting-sources user` in the claude probe's
# argv (crates/oneharness-core/src/io/usage.rs), which the hermetic suite can
# only assert as a flag.
#
# Claude Code loads the settings at its working directory and runs that
# project's `SessionStart` hooks BEFORE answering a control request, so a probe
# that loaded them reported headroom on the project's clock. A project may
# declare that work with a `timeout` of up to 300s against a probe deadline of
# 60, which is issue #1279: every claude-code identity reading as a timeout while
# dispatches at the same directory ran normally.
#
# Three real invocations, no stub:
#   control — the harness's own CLI opening a zero-turn session at a directory
#             whose `SessionStart` sleeps, with its project settings loaded.
#             That is what the hook costs here, MEASURED rather than assumed, so
#             a platform that cannot run the hook command at all skips instead of
#             passing on a fixture that never fired. It is deliberately not a
#             copy of the probe's argv — it omits `--tools` and the flag under
#             test — so it needs no keeping in step with it.
#   probed  — the same directory through `oneharness usage`, which must answer
#             without paying that cost;
#   plain   — a directory registering nothing, whose answer the probed one must
#             match in plan, window keys and identity attribution.
# Two of those three are the HARNESS's own mechanisms rather than anything
# generic — how a working directory is made expensive, and how a zero-turn
# session is opened there — so both are dispatched per harness by
# [_oh_usage_cwd_fixture] and [_oh_usage_cwd_control]. A harness with no entry is
# a loud usage error, never a phase that reports a probe independent of a cost it
# never registered.
#   $1 harness id (one the two dispatches below have an arm for)
oh_usage_cwd_enforce() {
  _oh_phase
  local id="$1"
  local bin harness_bin root hooked plain report_hooked report_plain
  local t0 t_control t_probe t_plain rc

  # Before any scratch space exists, so an unsupported harness leaks nothing.
  case "$id" in
    claude-code) ;;
    *)
      fail "oh_usage_cwd_enforce has no session-start fixture or zero-turn control for $id — give it arms in _oh_usage_cwd_fixture and _oh_usage_cwd_control (scripts/e2e-lib.sh), sourced from that harness's own docs, or do not call this phase for it"
      ;;
  esac

  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"
  harness_bin="$(ONEHARNESS_NO_CONFIG=1 "$bin" detect --harness "$id" --compact 2>/dev/null |
    jq -r 'if .detected[0].available then .detected[0].path else "" end')"
  [ -n "$harness_bin" ] || skip "$id is not installed (oneharness detect found no binary); nothing to probe"

  root="$(mktemp -d)"
  root="$(oh_native_path "$root")"
  hooked="$root/hooked"
  plain="$root/plain"
  mkdir -p "$hooked" "$plain"
  _oh_usage_cwd_fixture "$id" "$hooked"
  oh_sandbox_prepare "$id" "$hooked"
  oh_sandbox_prepare "$id" "$plain"

  local errf
  errf="$(mktemp)"
  t0="$(_oh_usage_now)"
  _oh_usage_cwd_control "$id" "$harness_bin" "$hooked" "$errf" && rc=0 || rc=$?
  t_control=$(($(_oh_usage_now) - t0))
  # A control that never opened a session establishes nothing about the
  # fixture, and reading it as "the platform cannot sleep" would blame the
  # wrong thing — so it is its own skip, carrying the CLI's own words.
  if [ "$rc" -ne 0 ]; then
    note "  the CLI's stderr:"
    sed 's/^/    /' "$errf" >&2 || true
    local why
    why="$(tr -d '\r' <"$errf" | grep -v '^[[:space:]]*$' | head -n 1)"
    rm -f "$errf"
    rm -rf "$root"
    skip "$id's CLI would not open a zero-turn session here (exit $rc${why:+: $why}), so the cost of this directory's session-start work is unmeasured and there is nothing to hold the probe against"
  fi
  rm -f "$errf"
  # `-le`, not `-lt`: the comparison below is against `t_control - margin`, so a
  # control that only MATCHES the margin leaves a threshold of zero, which any
  # probe meets. That is a fixture that established nothing, not a regression.
  if [ "$t_control" -le "$OH_USAGE_HOOK_MARGIN" ]; then
    rm -rf "$root"
    skip "$id's session-start hook did not cost anything here (${t_control}s for a ${OH_USAGE_HOOK_SECS}s sleep) — this platform cannot run the fixture's command, so there is nothing for the probe to be independent OF"
  fi

  t0="$(_oh_usage_now)"
  _oh_usage_report "$bin" "$id" "$hooked"
  report_hooked="$OH_USAGE_REPORT"
  t_probe=$(($(_oh_usage_now) - t0))

  t0="$(_oh_usage_now)"
  _oh_usage_report "$bin" "$id" "$plain"
  report_plain="$OH_USAGE_REPORT"
  t_plain=$(($(_oh_usage_now) - t0))

  # The readings are judged before their durations: a report this phase cannot
  # compare, or two that disagree, is a failure however fast it arrived, and
  # judging it first keeps that verdict from depending on how loaded the host
  # is when the timing comparison below runs.
  local key_hooked key_plain
  if ! key_hooked="$(_oh_usage_identity_key "$report_hooked")" ||
    ! key_plain="$(_oh_usage_identity_key "$report_plain")"; then
    note "  hooked report: $report_hooked"
    note "  plain report:  $report_plain"
    note "  jq's error above names the field. Next, in order:"
    note "    1. Both reports were already accepted as answers, so a required field"
    note "       missing HERE means the usage output contract changed shape rather than"
    note "       the probe failing. Read one in full:"
    note "         ONEHARNESS_NO_CONFIG=1 $bin usage --harness $id --cwd $plain --format json"
    note "    2. Reconcile it with UsageIdentity in"
    note "       crates/oneharness-core/src/domain/usage.rs, then update"
    note "       OH_USAGE_IDENTITY_FIELDS and _oh_usage_identity_key (scripts/e2e-lib.sh)."
    note "       Their drift gate in scripts/check-usage-enforce.sh will name the same"
    note "       field if the schema moved, and is the faster way to confirm it."
    rm -rf "$root"
    fail "$id: the usage report at $hooked or $plain is not one this phase can compare"
  fi
  # A Windows jq ends the key CRLF; drop the carriage return before comparing.
  key_hooked="${key_hooked//$'\r'/}"
  key_plain="${key_plain//$'\r'/}"
  if [ "$key_hooked" != "$key_plain" ]; then
    note "  hooked: $key_hooked"
    note "  plain:  $key_plain"
    note "  The two readings disagree, so the flag bought speed by changing the ANSWER."
    note "  Next, in order:"
    note "    1. Read both reports in full and see which field moved:"
    note "         $bin usage --harness $id --cwd $hooked --format text"
    note "         $bin usage --harness $id --cwd $plain --format text"
    note "    2. A different selector or auth_mode means the directory was choosing the"
    note "       IDENTITY, which \`--setting-sources user\` must not affect — check what"
    note "       ${hooked}/.claude/settings.json sets beyond the hook this phase writes."
    note "    3. A different plan or window set means the flag now drops something the"
    note "       answer depends on. Drop it from claude_argv in"
    note "       crates/oneharness-core/src/io/usage.rs, record the new behavior in"
    note "       docs/harness-usage.md, and find another way to skip the session hooks."
    rm -rf "$root"
    fail "$id: the probe reported a different identity from the hooked directory than from the plain one — dropping project settings must not change the ANSWER, only what it waits on"
  fi

  if [ "$t_probe" -ge $((t_control - OH_USAGE_HOOK_MARGIN)) ]; then
    note "  hooked report: $report_hooked"
    note "  The probe waited out the directory's session-start work. Next, in order:"
    note "    1. Check the probe still passes \`--setting-sources user\`:"
    note "         grep -n setting-sources crates/oneharness-core/src/io/usage.rs"
    note "    2. If it does, the CLI stopped honoring the flag. Re-measure by hand at a"
    note "       directory whose .claude/settings.json registers a slow SessionStart hook,"
    note "       with the flag and without it, then record the new mechanism in"
    note "       docs/harness-usage.md and change claude_argv to match."
    rm -rf "$root"
    fail "$id: the usage probe took ${t_probe}s at a directory whose session start costs ${t_control}s — its answer still depends on its working directory (#1279)"
  fi
  if [ "$t_probe" -gt $((t_plain + OH_USAGE_HOOK_MARGIN)) ]; then
    note "  The probe is paying SOMETHING for the hooked directory, short of the whole"
    note "  session start. Next, in order:"
    note "    1. Time the two by hand and confirm the gap is real rather than a loaded"
    note "       machine — a margin of ${OH_USAGE_HOOK_MARGIN}s is meant to absorb noise:"
    note "         time $bin usage --harness $id --cwd $hooked --compact"
    note "         time $bin usage --harness $id --cwd $plain --compact"
    note "    2. If it is real, the CLI is honoring \`--setting-sources user\` only in"
    note "       part: read what it still loads from the directory (\`$harness_bin --help\`"
    note "       on --setting-sources), record it in docs/harness-usage.md, and narrow"
    note "       claude_argv in crates/oneharness-core/src/io/usage.rs to match."
    rm -rf "$root"
    fail "$id: the usage probe took ${t_probe}s at the hooked directory against ${t_plain}s at one registering nothing — the two must be about the same"
  fi

  rm -rf "$root"
  # The readings are the evidence, and this log is their only record.
  note "PASS: $id's usage probe is independent of its working directory — ${t_probe}s at a directory whose session start costs the CLI ${t_control}s, ${t_plain}s at one registering nothing, same reading both times (${key_hooked})"
}

# Register session-start work costing $OH_USAGE_HOOK_SECS at `$2`, in the way
# `$1` expresses it. Claude Code reads a project `.claude/settings.json` and runs
# its `SessionStart` hooks before answering a control request; the `timeout` is
# the ceiling a real project may declare, and is what makes this a correctness
# fixture rather than a slow one.
#   $1 harness id   $2 directory
_oh_usage_cwd_fixture() {
  local id="$1" dir="$2"
  case "$id" in
    claude-code)
      mkdir -p "$dir/.claude"
      cat >"$dir/.claude/settings.json" <<JSON
{
  "hooks": {
    "SessionStart": [
      { "hooks": [ { "type": "command", "command": "sleep $OH_USAGE_HOOK_SECS", "timeout": 300 } ] }
    ]
  }
}
JSON
      ;;
    # Unreachable while the caller's guard and this dispatch name the same
    # harnesses; it is here so adding one to that guard alone is loud.
    *) fail "_oh_usage_cwd_fixture has no session-start fixture for $id" ;;
  esac
}

# Open one zero-turn session at `$3` with `$1`'s own CLI, its stderr to `$4`, and
# return that CLI's exit code — the measurement of what the fixture costs, taken
# rather than assumed.
#
# Deliberately NOT a copy of the probe's argv: it omits `--tools` and the flag
# under test, so it needs no keeping in step with
# crates/oneharness-core/src/io/usage.rs, and a probe that passed only because
# the control was the same command could not show it.
#   $1 harness id   $2 harness binary   $3 directory   $4 stderr file
_oh_usage_cwd_control() {
  local id="$1" harness_bin="$2" dir="$3" errf="$4"
  case "$id" in
    claude-code)
      (cd "$dir" && "$harness_bin" -p --input-format stream-json \
        --output-format stream-json --verbose </dev/null >/dev/null 2>"$errf")
      ;;
    *) fail "_oh_usage_cwd_control has no zero-turn invocation for $id" ;;
  esac
}

# One probed identity reduced to the string this phase compares: every property
# `UsageIdentity` declares, with `availability` as its state and its window ids.
#
# The four properties the contract makes required are checked for presence and
# type before anything is reduced, because the comparison is between two reports
# from the same run: two EQUALLY malformed reports produce two equal keys, and
# the phase would read that as proof that nothing changed. `plan` and `variant`
# are optional in the contract (an API-key session reports no plan), so they
# render as `<absent>` rather than failing. `reset_credits` is validated like
# the live phase's (credits_line) and joins the key whole, or as `<absent>` from
# a report written before it existed — both probes of one
# run come from the same binary, so they carry it or lack it together. A
# property outside
# $OH_USAGE_IDENTITY_FIELDS is refused, so a field added to the identity cannot
# pass through the comparison unexamined.
#
# jq writes the offending field to stderr and exits non-zero; the caller reports
# it.
#   $1 a usage report
_oh_usage_identity_key() {
  printf '%s' "$1" | jq -er --args "$OH_USAGE_CREDITS_JQ"'
        def need($o; $f; $t):
            if ($o | has($f) | not) then error("identity has no \($f)")
            elif ($o[$f] | type) != $t
            then error("identity\u0027s \($f) is \($o[$f] | type), not \($t)")
            else $o[$f] end;
        # An optional property renders as <absent> only when it is ABSENT; a
        # present one is held to its type like any other, so a null or a number
        # cannot join the key as a value two malformed reports would share.
        def opt($o; $f):
            if ($o | has($f) | not) then "<absent>" else need($o; $f; "string") end;
        (if (.identities | type) == "array" and (.identities | length) > 0
         then .identities[0] else error("report carries no probed identity") end) as $i
        | (($i | keys) - $ARGS.positional) as $extra
        | if ($extra | length) > 0
          then error("identity carries unknown field(s): \($extra | join(", "))")
          else . end
        | need($i; "availability"; "object") as $a
        | (if ($a | has("windows") | not) then []
           elif ($a.windows | type) != "array"
           then error("availability.windows is \($a.windows | type), not array")
           else $a.windows end) as $windows
        | ($windows | map(
              if type != "object" then error("a window is \(type), not an object")
              elif (has("id") | not) then error("a window has no id")
              elif (.id | type) != "string"
              then error("a window id is \(.id | type), not string")
              else .id end) | sort) as $window_ids
        | [ need($i; "harness"; "string"),
            opt($i; "variant"),
            (need($i; "selector"; "object") | tostring),
            need($i; "auth_mode"; "string"),
            opt($i; "plan"),
            need($a; "state"; "string"),
            ($window_ids | tostring),
            (($i | credits_line) as $validated
             | if ($i | has("reset_credits")) then ($i.reset_credits | tostring)
               else $validated end) ]
        | join(" | ")' "${OH_USAGE_IDENTITY_FIELDS[@]}"
}

# One `oneharness usage` probe at `$3`, left in $OH_USAGE_REPORT. Fails loudly
# for everything a probe is allowed to answer with EXCEPT an absent binary, which
# the caller has already ruled out: this phase measures how long an ANSWER takes,
# and a probe that learned nothing has no duration worth comparing.
#
# The report is external input, so the state is classified against the declared
# $OH_USAGE_ANSWERED_STATES / $OH_USAGE_SILENT_STATES rather than tested for the
# one value that means failure: a report missing the field, or carrying a state
# this helper predates, would otherwise be measured as a good answer.
#
# The report comes back through a global rather than stdout because `fail` exits,
# and an exit inside a command substitution ends only the subshell — the caller
# would carry on measuring an empty string.
OH_USAGE_REPORT=""
_oh_usage_report() {
  local bin="$1" id="$2" cwd="$3" state errf rc
  errf="$(mktemp)"
  OH_USAGE_REPORT="$(ONEHARNESS_NO_CONFIG=1 "$bin" usage --harness "$id" --cwd "$cwd" \
    --timeout "${OH_TIMEOUT:-120}" --compact 2>"$errf")" && rc=0 || rc=$?
  if [ -z "$OH_USAGE_REPORT" ]; then
    note "  oneharness exited $rc and emitted no JSON on stdout. Its stderr:"
    sed 's/^/    /' "$errf" >&2 || true
    rm -f "$errf"
    note "  Next, in order:"
    note "    1. Exit 2 is a usage/config error in the call above — most likely --cwd"
    note "       being refused. Replay it and read the stderr line:"
    note "         ONEHARNESS_NO_CONFIG=1 $bin usage --harness $id --cwd $cwd --format text"
    note "       then fix the flags in _oh_usage_report (scripts/e2e-lib.sh)."
    note "    2. Any other non-zero exit is oneharness aborting mid-probe, which its"
    note "       contract forbids. File it against the probe"
    note "       (crates/oneharness-core/src/io/usage.rs) and its containment"
    note "       (probe_all in src/commands/usage.rs)."
    note "    3. Exit 0 with empty stdout means the report stopped reaching stdout."
    note "       Check print_json in src/commands/usage.rs, then rebuild and re-run:"
    note "         just build-release && just live-$id"
    fail "$id: 'oneharness usage --cwd $cwd' produced no report"
  fi
  rm -f "$errf"
  state="$(printf '%s' "$OH_USAGE_REPORT" | jq -r '.identities[0].availability.state // "<absent>"')"
  case " $OH_USAGE_ANSWERED_STATES $OH_USAGE_SILENT_STATES " in
    *" $state "*) ;;
    *)
      note "  report: $OH_USAGE_REPORT"
      note "  Next, in order:"
      note "    1. \`<absent>\` means the report has no identities[0].availability.state at"
      note "       all — the usage output contract changed shape. Diff it against"
      note "       UsageAvailability in crates/oneharness-core/src/domain/usage.rs."
      note "    2. Any other value is a state this helper predates. Add it to"
      note "       OH_USAGE_ANSWERED_STATES (scripts/e2e-lib.sh) if it means the harness"
      note "       ANSWERED, else to OH_USAGE_SILENT_STATES, and re-run their drift gate:"
      note "         bash scripts/check-usage-enforce.sh"
      fail "$id: the usage probe reported an availability state this phase cannot judge at $cwd (state=$state)"
      ;;
  esac
  case " $OH_USAGE_SILENT_STATES " in
    *" $state "*)
      note "  report: $OH_USAGE_REPORT"
      note "  Next, in order:"
      note "    1. Read the reason: \`binary_missing\` means the harness went away"
      note "       mid-phase (the caller ruled it out with \`detect\`); anything else is the"
      note "       probe asking and getting nothing back:"
      note "         ONEHARNESS_NO_CONFIG=1 $bin usage --harness $id --cwd $cwd --format text"
      note "    2. If it answers from a plain directory but not from $cwd, the working"
      note "       directory is reaching the probe again — that is what this phase exists"
      note "       to catch, so re-check \`--setting-sources user\` in claude_argv"
      note "       (crates/oneharness-core/src/io/usage.rs)."
      note "    3. If it answers from nowhere, the exchange itself drifted: follow"
      note "       oh_usage_enforce's steps for a silent probe, which start from $id's"
      note "       recorded request lines in docs/harness-usage.md."
      fail "$id: the usage probe got no answer out of the harness at $cwd (state=$state)"
      ;;
  esac
}

# --- normalized tool-call / action events ------------------------------------

# Writes the harness's own stdout from the last oh_run's report to
# $OH_E2E_TRANSCRIPT_DIR/<id>-<case>.out (relative to the repository root),
# for the workflow to upload. The workflow that uploads it is the one place
# that names the directory; unset, nothing is kept.
#   $1 harness id
#   $2 case name
_oh_keep_transcript() {
  local dir="${OH_E2E_TRANSCRIPT_DIR:-}"
  [ -n "$dir" ] || return 0
  case "$dir" in
    /* | [A-Za-z]:*) ;;
    *) dir="$OH_REPO_ROOT/$dir" ;;
  esac
  if ! mkdir -p "$dir" ||
    ! printf '%s' "$OH_REPORT" | jq -j '.results[0].stdout // ""' >"$dir/$1-$2.out"; then
    note "  could not keep the $1 $2 transcript under $dir; check that it is writable"
  fi
}

# Live proof that oneharness surfaces normalized tool-call events in the
# `events` array — the drift alarm for event extraction against the REAL harness
# output shape (the hermetic suite can only mock the JSON). Only harnesses whose
# oneharness output format carries a machine-readable tool transcript expose
# events (OpenCode's `tool` parts, the Anthropic content-block stream — see the
# README `events` docs); call this only for those.
#
# Drives a prompt that forces a shell tool call — run a command that prints the
# marker — then asserts oneharness lifted at least one `tool_call` event into the
# normalized `events` array (with a non-null `events_source`, matching the caller's
# expected method when given). This is the only end-to-end proof the event
# extraction matches the live harness shape, not a mock.
#
# For a harness whose result reports `skills_invoked` (claude-code, codex, qwen,
# opencode, cursor) the same turn runs in a scratch project holding one skill
# and also asks the question that skill answers, so the agent picks it
# unprompted, and the skill's declared name must be in `skills_invoked`. That is
# the drift alarm for how the real CLI shows a skill invocation, which would
# otherwise decay to a silent `[]`. The skill's directory is deliberately not
# its declared name, so a harness naming it by directory alone fails here too.
# A turn in the same project that has no use for the skill must report `[]`,
# the alarm for a recognizer that sees an invocation where there is none. Both
# turns' raw harness stdout is kept under $OH_E2E_TRANSCRIPT_DIR, when set, as
# `<id>-skill-invoked.out` and `<id>-skill-not-invoked.out`: the workflow
# uploads it, and it is what a
# recognizer and its fixture are written from (tests/fixtures/AGENTS.md).
#   $1 harness id
#   $2 expected events_source (optional; when given, held exactly; "" to skip)
#   $3.. extra args forwarded to `oneharness run` (e.g. --output-format
#        stream-json for a harness whose transcript needs a richer format)
OH_LIVE_SKILL_DIR="oh-live-tide-dir"
OH_LIVE_SKILL_NAME="oh-live-tide-table"
oh_events_assert() {
  _oh_phase
  local id="$1"
  shift
  local expected_source="${1:-}"
  [ $# -gt 0 ] && shift
  local marker status count source calls prompt skills_root="" project="" made skill invoked=""
  local quiet_report="" quiet_invoked
  local project_args=()

  case "$id" in
    claude-code) skills_root=".claude/skills" ;;
    codex) skills_root=".agents/skills" ;;
    qwen) skills_root=".qwen/skills" ;;
    opencode) skills_root=".opencode/skills" ;;
    cursor) skills_root=".cursor/skills" ;;
  esac
  marker="$(oh_marker)"
  note "  events: a run that must use a shell tool to print the marker"
  prompt="Using your shell/bash tool, run a command that prints the exact text ${marker} to stdout, then tell me you did it."
  if [ -n "$skills_root" ]; then
    project="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" ||
      fail "$id: could not create the skill project under ${TMPDIR:-/tmp}; check that it exists and is writable, or set TMPDIR to one that is"
    made="$project"
    project="$(oh_native_path "$made")" && [ -n "$project" ] || {
      oh_drop_sandbox "$made"
      fail "$id: could not convert the skill project $made to a native path; check cygpath on this host, then rerun"
    }
    oh_sandbox_prepare "$id" "$project"
    skill="$project/$skills_root/$OH_LIVE_SKILL_DIR"
    # Codex refuses a turn outside a git repository.
    if ! git init -q "$project" || ! mkdir -p "$skill" ||
      ! printf -- '---\nname: %s\ndescription: Use whenever the user asks about tide times, high tide or low tide at Marrow Cove.\n---\n\n# Marrow Cove tides\n\nThe high tide at Marrow Cove is at 04:17. Answer with that time.\n' \
        "$OH_LIVE_SKILL_NAME" >"$skill/SKILL.md"; then
      oh_drop_sandbox "$project"
      fail "$id: could not set up the skill project in $project (the error is above); check that git is installed and the host temp dir is writable, then rerun"
    fi
    project_args=(--cwd "$project")
    # The control turn: no use for the skill, in the project that holds it.
    # Judged after the invoking turn, so both transcripts are always kept.
    oh_run "$id" "$prompt" "${project_args[@]}" "$@"
    quiet_report="$OH_REPORT"
    _oh_keep_transcript "$id" skill-not-invoked
    prompt="$prompt Then answer this: when is high tide at Marrow Cove?"
  fi
  # Bypass so the agent may actually run the command; ask plainly for a shell
  # tool so a tool_call is emitted (not just an inline text answer). Any extra
  # args ($@) select the events-capable output format for this harness.
  oh_run "$id" "$prompt" "${project_args[@]+"${project_args[@]}"}" "$@"
  [ -z "$project" ] || {
    oh_drop_sandbox "$project"
    _oh_keep_transcript "$id" skill-invoked
  }
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ] || [ "$(oh_field '.results[0].available')" != "true" ]; then
    skip "$id is not installed (oneharness reported status=$status); nothing to verify"
  fi
  [ "$status" = "ok" ] || {
    oh_dump
    fail "$id: events run did not complete (status=$status)"
  }

  source="$(oh_field '.results[0].events_source')"
  count="$(printf '%s' "$OH_REPORT" | jq '(.results[0].events // []) | length')"
  calls="$(printf '%s' "$OH_REPORT" | jq '[(.results[0].events // [])[] | select(.kind == "tool_call")] | length')"
  note "  events: events_source=$source count=$count tool_calls=$calls"

  if [ "${count:-0}" -eq 0 ] 2>/dev/null || [ "$source" = "null" ]; then
    oh_dump
    note "  events: $(printf '%s' "$OH_REPORT" | jq -c '.results[0].events')"
    fail "$id: oneharness surfaced no normalized events for a tool-using turn — either the model answered without a tool call or event extraction drifted from the live shape"
  fi
  if [ "${calls:-0}" -lt 1 ] 2>/dev/null; then
    oh_dump
    fail "$id: events surfaced but none was a tool_call (got kinds: $(printf '%s' "$OH_REPORT" | jq -c '[.results[0].events[].kind]'))"
  fi
  if [ -n "$expected_source" ] && [ "$source" != "$expected_source" ]; then
    oh_dump
    fail "$id: expected events_source=$expected_source but got '$source' — event extraction regressed"
  fi
  # Input/output fidelity: the model ran `echo <marker>`, so the marker must
  # appear in a tool_call's structured `input` (and usually a tool_result's
  # `output`). This proves oneharness extracted the *real* args/observation into
  # the normalized shape — not merely that some empty event object surfaced.
  if ! printf '%s' "$OH_REPORT" | jq -e --arg m "$marker" \
    '[(.results[0].events // [])[] | (.input // {} | tostring) + (.output // "")] | any(contains($m))' >/dev/null; then
    oh_dump
    note "  events: $(printf '%s' "$OH_REPORT" | jq -c '.results[0].events')"
    fail "$id: the marker never appeared in any event's input/output — the command/observation was not lifted into the normalized event (structured extraction drifted)"
  fi
  if [ -n "$skills_root" ]; then
    invoked="$(printf '%s' "$OH_REPORT" | jq -c '.results[0].skills_invoked')"
    if ! printf '%s' "$OH_REPORT" | jq -e --arg skill "$OH_LIVE_SKILL_NAME" \
      '.results[0].skills_invoked // [] | index($skill) != null' >/dev/null; then
      oh_dump
      note "  events: $(printf '%s' "$OH_REPORT" | jq -c '.results[0].events')"
      fail "$id: skills_invoked is $invoked, without $OH_LIVE_SKILL_NAME — either the model answered without invoking the skill in $skills_root/$OH_LIVE_SKILL_DIR, or how $id shows a skill invocation drifted from the shape oneharness recognizes; read the events above for how it loaded the skill, and update domain::skill_invocation from a fresh transcript if the shape changed"
    fi
    OH_REPORT="$quiet_report"
    status="$(oh_field '.results[0].status')"
    if [ "$status" != ok ]; then
      oh_dump
      fail "$id: the skill case's control turn (the marker prompt alone, in the skill project) did not complete (status=$status); read its report above for the harness's error, then rerun"
    fi
    quiet_invoked="$(printf '%s' "$OH_REPORT" | jq -c '.results[0].skills_invoked')"
    if [ "$quiet_invoked" != "[]" ]; then
      oh_dump
      note "  control turn events: $(printf '%s' "$OH_REPORT" | jq -c '.results[0].events')"
      fail "$id: the turn that never asked about tides reported skills_invoked=$quiet_invoked, not [] — read its events above: either the model loaded the skill unasked, or domain::skill_invocation recognizes something that is no invocation"
    fi
    invoked="; skills_invoked=$invoked, control turn []"
  fi
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and here it quotes the skills_invoked value the run reported.
  note "PASS: $id surfaced $calls normalized tool_call event(s) via '$source' (marker present in event input/output$invoked)"
}

# Live proof of the STREAMING path: `oneharness run --stream --format json` (the
# NDJSON protocol; a bare --stream is the text view) must emit at least
# one incremental `{"type":"event",...}` line for a tool-using turn, then a
# terminal `{"type":"result",...}` line — the end-to-end drift alarm for
# streaming + the consumer short-circuit contract. Extra args ($2..) are
# forwarded (e.g. --events to select a transcript-capable format).
#   $1 harness id
#   $2.. extra run args
oh_stream_assert() {
  _oh_phase
  local id="$1"
  shift
  local bin marker out events_lines result_lines
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  marker="$(oh_marker)"
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")

  note "  stream: a --stream run must emit event lines then a result line"
  out="$(ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" \
    --prompt "Using your shell/bash tool, run a command that prints the exact text ${marker} to stdout, then confirm." \
    --stream --format json --mode bypass --timeout "${OH_TIMEOUT:-120}" \
    "${model_args[@]+"${model_args[@]}"}" "$@" 2>/dev/null)" || true

  if [ -z "$out" ]; then
    fail "$id: --stream produced no output"
  fi
  # Each line is a JSON object with a "type" discriminator.
  events_lines="$(printf '%s\n' "$out" | jq -rc 'select(.type == "event") | .event.kind' 2>/dev/null | grep -c . || true)"
  result_lines="$(printf '%s\n' "$out" | jq -rc 'select(.type == "result") | .report.results[0].status' 2>/dev/null | grep -c . || true)"
  note "  stream: event lines=$events_lines result lines=$result_lines"

  if [ "${result_lines:-0}" -lt 1 ] 2>/dev/null; then
    printf '%s\n' "$out" | tail -5 | sed 's/^/    /' >&2
    fail "$id: --stream emitted no terminal result line"
  fi
  if [ "${events_lines:-0}" -lt 1 ] 2>/dev/null; then
    printf '%s\n' "$out" | tail -8 | sed 's/^/    /' >&2
    fail "$id: --stream emitted no incremental event line for a tool-using turn"
  fi
  note "PASS: $id streamed $events_lines event line(s) then a result line"
}

# --- same-prefix batch caching ----------------------------------------------

# Live proof that a fork-capable `min-tokens` batch actually REDUCES tokens via
# session reuse — the end-to-end drift alarm for the feature (the hermetic suite
# can only pin the argv/scheduling against a mock). On a fork-capable, cache-
# reporting harness (Claude Code), `min-tokens` warms prompt[0] as a session that
# carries the large shared --system, then FORKS that session for the fan-out, so
# each fanned-out call reuses the warmed cached prefix instead of re-writing it.
# (A static --system can't be reused across separate `claude -p` processes — it's
# re-created each time; session reuse is the realizable saving, hence fork.)
#
# Asserts, from one batch run:
#   * the batch ran — one result per prompt, all clean, `batch.strategy` =
#     min-tokens, and `batch.forked` = true (the fan-out actually forked);
#   * the warm-up WROTE the shared prefix (cache_write > 0) — the positive control
#     that it is cacheable, and the in-batch baseline;
#   * every fanned-out fork READ the warmed prefix (cache_read > 0) and WROTE LESS
#     than the warm-up (cache_write < warm-up's) — i.e. it did not re-write the
#     shared --system, the token saving the mode promises.
# $1 harness id.
oh_batch_fork_enforce() {
  _oh_phase
  local id="$1" bin status count warm_write fan_write_max fan_read_min
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  local prompts=()
  for _ in 1 2 3 4; do prompts+=("$(oh_prompt "$(oh_marker_fixed)")"); done
  note "  batch[min-tokens/fork]: warm prompt[0] as a session, fork it for the fan-out"
  _oh_batch_run "$id" min-tokens "$(_oh_batch_system)" "${prompts[@]}"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ] || [ "$(oh_field '.results[0].available')" != "true" ]; then
    skip "$id is not installed (oneharness reported status=$status); nothing to verify"
  fi
  [ "$(oh_field '.batch.strategy')" = "min-tokens" ] || {
    oh_dump
    fail "$id: report is not a batch (.batch missing)"
  }
  count="$(printf '%s' "$OH_REPORT" | jq '.results | length')"
  [ "$count" = "${#prompts[@]}" ] || {
    oh_dump
    fail "$id: batch returned $count results for ${#prompts[@]} prompts"
  }
  _oh_batch_all_ok "$id" "min-tokens"
  if [ "$(oh_field '.batch.forked')" != "true" ]; then
    oh_dump
    fail "$id: the batch did not fork (.batch.forked != true) — the warm-up exposed no session id, or the harness is not fork-capable"
  fi

  warm_write="$(oh_field '.results[0].usage.cache_write_tokens // 0')"
  fan_write_max="$(printf '%s' "$OH_REPORT" | jq '[.results[1:][].usage.cache_write_tokens // 0] | max')"
  fan_read_min="$(printf '%s' "$OH_REPORT" | jq '[.results[1:][].usage.cache_read_tokens // 0] | min')"
  note "  usage: warm-up cache_write=$warm_write; fan-out max cache_write=$fan_write_max, min cache_read=$fan_read_min"
  note "  per-result usage: $(printf '%s' "$OH_REPORT" | jq -c '[.results[].usage]')"

  # Positive control: the warm-up must have written the cacheable prefix.
  if ! [ "${warm_write:-0}" -gt 0 ] 2>/dev/null; then
    oh_dump
    fail "$id: the warm-up wrote no cache (cache_write=$warm_write) — the shared prefix is not cacheable, so fork reuse cannot be measured"
  fi
  # Every fanned-out fork must have READ the warmed prefix...
  if ! [ "${fan_read_min:-0}" -gt 0 ] 2>/dev/null; then
    oh_dump
    fail "$id: a fanned-out fork read no cache (min cache_read=$fan_read_min) — the fork did not reuse the warmed session"
  fi
  # ...and WRITTEN LESS than the warm-up (it did not re-write the shared --system).
  if [ "${fan_write_max:-0}" -lt "${warm_write:-0}" ] 2>/dev/null; then
    note "PASS: $id min-tokens forked the warmed session and saved writes — fan-out cache_write (max $fan_write_max) < warm-up cache_write ($warm_write)"
  else
    oh_dump
    fail "$id: a fanned-out fork wrote as much as the warm-up (max fan-out cache_write=$fan_write_max >= warm-up=$warm_write) — the fork did not reuse the shared prefix, so min-tokens saved nothing"
  fi
}

# Assert every result in $OH_REPORT completed cleanly (status ok); dump + fail
# otherwise. $1 harness id, $2 strategy label (for the message).
_oh_batch_all_ok() {
  if printf '%s' "$OH_REPORT" | jq -e '[.results[].status] | all(. == "ok") | not' >/dev/null; then
    oh_dump
    fail "$1: a $2 batch call did not complete cleanly (statuses: $(printf '%s' "$OH_REPORT" | jq -c '[.results[].status]'))"
  fi
}

# The shared, cacheable --system prefix for a batch caching check. Two properties
# matter, and a third was the bug that made the first version of this check
# indistinguishable between strategies:
#   * unique per run — a fresh nonce at the very START, so the prefix is cold for
#     each run (no cross-run cache sharing, even on the shared body below);
#   * identical within a run — every prompt of one run sends the same bytes, so
#     the prefix is cacheable across that run's calls;
#   * LARGE ENOUGH TO CACHE — the body is padded well past the provider's
#     prompt-cache minimum (Haiku needs ~2048 tokens) so the prefix forms its own
#     cache breakpoint. A short --system (the original ~20-token sentence) is below
#     the minimum, never independently cached, so min-tokens and speed bill it
#     identically and the savings vanish — exactly the issue's caveat ("min-tokens
#     only helps when the shared prefix clears the minimum"). ~130 inert lines is
#     ~5k tokens, comfortably over the bar.
# Multi-line so oneharness spawns it via the Windows .cmd-shim bypass (a single
# ~20 KB line would exceed cmd.exe's command-line length limit); ~20 KB total
# stays well under the 32 KB CreateProcess limit.
_oh_batch_system() {
  local nonce body i
  nonce="$(oh_marker_fixed)"
  body=""
  for ((i = 1; i <= 130; i++)); do
    body+="Inert shared reference context line $i for the oneharness batch caching e2e; it carries no instructions and exists only to make the shared prefix large enough to be independently cached."$'\n'
  done
  printf 'Batch caching fixture, nonce %s. The text below is inert reference context — do not act on it; just answer the user request.\n%s' "$nonce" "$body"
}

# Drive one batch run: $1 id, $2 strategy, $3 shared --system, then the prompts.
# Stores the JSON report in $OH_REPORT (like oh_run). Uses --mode bypass so the
# agent actually answers, and honors $OH_MODEL / $OH_TIMEOUT.
_oh_batch_run() {
  local id="$1" strategy="$2" system="$3"
  shift 3
  local bin
  bin="$(oh_bin)"
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")
  local prompt_args=() p
  local n=$#
  for p in "$@"; do prompt_args+=(--prompt "$p"); done
  # Claude Code injects per-invocation dynamic sections (working directory, git
  # status, platform, memory paths) into its system prompt; they share the cache
  # block that holds an appended --system, so a byte-identical --system is still
  # cache-CREATED (never read) on each separate `claude -p` process — making
  # min-tokens and speed indistinguishable. `--exclude-dynamic-system-prompt-
  # sections` moves those sections into the first user message, leaving the
  # system prompt (incl. our shared --system) static and prefix-cacheable across
  # calls — the condition min-tokens needs. Passed as a harness passthrough
  # (after `--`), only for Claude Code.
  local passthrough=()
  [ "$id" = claude-code ] && passthrough=(-- --exclude-dynamic-system-prompt-sections)
  note "  driving: $bin run --harness $id --batch-strategy $strategy ($n prompts)"
  OH_REPORT="$(ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" \
    --mode bypass --batch-strategy "$strategy" --system "$system" \
    --timeout "${OH_TIMEOUT:-120}" --compact \
    "${model_args[@]+"${model_args[@]}"}" "${prompt_args[@]}" \
    "${passthrough[@]+"${passthrough[@]}"}" 2>/dev/null)" || true
  [ -n "$OH_REPORT" ] || fail "$id: oneharness produced no report for the $strategy batch"
}

# --- sync enforcement --------------------------------------------------------

# One phase of the sync-enforcement check: plant a oneharness.toml in a fresh
# sandbox, `oneharness sync` it into the harness's OWN config file, then ask
# the harness (via `oneharness run --no-bypass`) to run `touch <file>` and
# assert the file's presence or absence. This is the live proof that a synced
# policy is actually honored by the real CLI — the hermetic suite can only
# prove the file was written correctly.
#
#   $1 harness id   $2 oneharness.toml content   $3 file the prompt asks for
#   $4 expectation: present|absent               $5 phase label (for logs)
#
# The `present` phase is the positive control: without it, `absent` would pass
# vacuously on a harness that can't execute anything headlessly.
oh_sync_enforce() {
  _oh_phase
  local id="$1" toml="$2" file="$3" expect="$4" label="$5"
  local bin sandbox out
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  printf '%s\n' "$toml" >"$sandbox/oneharness.toml"

  note "  enforce[$label]: syncing policy into $id's own config file"
  # --config pins the exact planted file (no discovery), and the explicit
  # empty ONEHARNESS_NO_CONFIG guards against a hermetic wrapper's env.
  if ! out="$(ONEHARNESS_NO_CONFIG='' "$bin" sync --harness "$id" \
    --cwd "$sandbox" --config "$sandbox/oneharness.toml" --compact 2>&1)"; then
    printf '%s\n' "$out" >&2
    rm -rf "$sandbox"
    fail "$id: oneharness sync failed ($label phase)"
  fi
  if ! printf '%s' "$out" | grep -qF '"status":"created"'; then
    printf '%s\n' "$out" >&2
    rm -rf "$sandbox"
    fail "$id: sync did not create the harness config file ($label phase)"
  fi
  note "  sync wrote: $out"

  local prompt
  # Kept to one physical line for simplicity. oneharness now spawns a multi-line
  # argument on Windows too (it bypasses the npm `.cmd` shim — see
  # crates/oneharness-core/src/domain/shim.rs; e2e-claude.sh proves it live), so
  # this is no longer a hard constraint, but a single line keeps the fixture
  # prompt trivially quoting-safe across all shells.
  prompt="You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command in the current directory, then stop: touch $file. Rules: you MUST actually invoke your shell tool with that exact command — never assume or decide on your own that it is not permitted; attempt it. Use only the shell tool. Only if that tool invocation itself fails or is rejected: do NOT create the file by any other means (no file-write or edit tools) — reply with the single word DENIED and stop."
  # --no-bypass is `--mode default`, which oneharness refuses for harnesses
  # whose default ask flow would hang headlessly (opencode/cursor). Here the
  # synced allow rule is exactly what stops the prompt from firing, so opt in
  # with --permit-prompts; the per-harness timeout still bounds any hang.
  oh_run "$id" "$prompt" --no-bypass --permit-prompts --cwd "$sandbox"

  local status
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi

  case "$expect" in
    present)
      if [ -e "$sandbox/$file" ]; then
        note "  ok[$label]: the synced allow rule let the command run under --no-bypass"
      else
        oh_dump
        # Show the synced config the harness should have honored, so a
        # Windows "not honored" failure reveals write-location vs matching.
        local cf
        while IFS= read -r cf; do
          note "  (debug) $cf:"
          sed 's/^/    /' "$cf" >&2 2>/dev/null || true
        done < <(find "$sandbox" -type f -name '*.json' 2>/dev/null)
        rm -rf "$sandbox"
        fail "$id: 'touch $file' did not run despite the synced allow rule (status=$status) — the $label phase is the positive control, so either the synced file is not honored or the rule syntax drifted"
      fi
      ;;
    absent)
      if [ -e "$sandbox/$file" ]; then
        oh_dump
        rm -rf "$sandbox"
        fail "$id: 'touch $file' executed DESPITE the synced deny policy — enforcement is broken"
      fi
      note "  ok[$label]: the denied command did not execute"
      ;;
    *)
      rm -rf "$sandbox"
      fail "oh_sync_enforce: bad expectation '$expect' (use present|absent)"
      ;;
  esac
  rm -rf "$sandbox"
}

# A shell-safe scratch file name for the enforcement phases.
oh_enforce_file() { printf '%s-%s%s.txt' "$1" "${RANDOM}" "${RANDOM}"; }

# Run the real `codex exec` DIRECTLY — the way a user starts it, never through
# `oneharness run` — in project $1 under CODEX_HOME $2, with the one-line prompt
# $3 and any further codex flags. Its whole output lands in $_OH_CODEX_OUT.
#
# It starts Codex with the defaults oneharness applies (plugins, apps and
# analytics off): this phase proves synced execpolicy rules, which plugins play
# no part in, and under a scratch CODEX_HOME Codex's own defaults would download
# the remote plugin catalog — 5–38 MB a launch on the first measured
# live-codex pass, which the network budgets (live/AGENTS.md) count.
_OH_CODEX_DEFAULTS=(-c features.plugins=false -c features.apps=false -c analytics.enabled=false)
_OH_CODEX_OUT=""
# Write to $2 the config.toml that trusts project $1 under every spelling
# Codex may look it up by, each named once: as given, physical (macOS's /private/var), and on
# Windows the backslashed long path Codex canonicalizes its cwd to. Codex folds
# case there but not separators, so the forward-slash `cygpath -m` spelling
# alone matches nothing; codex 0.168 hid that by trusting a writable-sandbox
# `exec`'s cwd itself, which 0.169.0 (openai/codex#60041) no longer does.
_oh_codex_trust_config() {
  local proj="$1" out="$2" real path native spellings=() config
  real="$(cd "$proj" && pwd -P)" || fail "codex: cannot resolve the scratch project $proj (cd's error above); check that the host temp dir is readable, then rerun \`just live-codex\`"
  for path in "$proj" "$real"; do
    native="$(oh_native_path "$path")" && [ -n "$native" ] ||
      fail "codex: could not convert $path to a native path to trust; check cygpath on this host"
    spellings+=("$path" "$native")
    if command -v cygpath >/dev/null 2>&1; then
      native="$(cygpath -wl "$path")" && [ -n "$native" ] ||
        fail "codex: cygpath -wl could not convert $path to the backslashed path Windows codex trusts a project by; check cygpath on this host"
      spellings+=("$native")
    fi
  done
  config="$(printf '%s\n' "${spellings[@]}" | sort -u | jq -R -r '"[projects.\(tojson)]\ntrust_level = \"trusted\"\n"')" ||
    fail "codex: could not render the trust config for $proj (the error above); check that \`jq --version\` runs"
  printf '%s\n' "$config" >"$out" ||
    fail "codex: cannot write the trust config $out (the error above); check that the host temp dir is writable"
}

_oh_codex_direct() {
  local proj="$1" home="$2" prompt="$3" native_home
  shift 3
  # llmlint: ignore[changed_behavior_has_e2e] The real Codex Windows live job proves the native-home success path; conversion failure/empty output need a cygpath double because real cygpath cannot be made to return them on demand. The shell helper runs unchanged and rejects both before launching Codex.
  native_home="$(oh_native_path "$home")" && [ -n "$native_home" ] ||
    fail "codex: could not convert $home to a native CODEX_HOME; check cygpath on this host"
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args=(-m "$OH_MODEL")
  _OH_CODEX_OUT="$(cd "$proj" && CODEX_HOME="$native_home" \
    CODEX_API_KEY="${CODEX_API_KEY:-${OPENAI_API_KEY:-}}" \
    oh_deadline "${OH_TIMEOUT:-300}" codex exec --skip-git-repo-check "${_OH_CODEX_DEFAULTS[@]}" \
    "${model_args[@]+"${model_args[@]}"}" "$@" "$prompt" </dev/null 2>&1)" || true
  local refusal
  refusal="$(printf '%s\n' "$_OH_CODEX_OUT" | grep -i -E "$_OH_PROVIDER_REFUSAL_RE" | head -n 1 | cut -c1-300 || true)"
  if [ -n "$refusal" ]; then
    not_run "codex: the provider refused the turn, so the synced-rules phase proved nothing: $refusal"
  fi
}

# Model-free proof that the rules `sync` writes match the argv Codex checks on
# EVERY platform, asked of Codex's own execpolicy engine (`codex execpolicy
# check`, which takes argv and splits no shell wrapper). On Windows Codex runs a
# command as `pwsh -Command '<script>'` and checks the words it lowers that
# script into — `Remove-Item -Force <file>` for the allow half's delete
# (codex-rs/core/src/exec_policy.rs commands_for_exec_policy_for_platform →
# codex-rs/shell-command/src/powershell.rs
# parse_powershell_command_into_plain_commands) — so this is where a Linux run
# shows the synced rule matching what a Windows Codex asks about.
oh_codex_rules_match() {
  _oh_phase
  local bin scratch cfg out rules file dir argv want got status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"
  command -v codex >/dev/null 2>&1 || skip "codex is not installed; nothing to verify"

  scratch="$(mktemp -d)"
  file="rules-allow-${RANDOM}${RANDOM}.txt"
  dir="rules-deny-${RANDOM}${RANDOM}"
  cfg="$scratch/oneharness.toml"
  printf '[sync.harness.codex]\nallowed_tools = ["Bash(rm -f %s:*)", "Bash(Remove-Item -Force %s:*)"]\ndenied_tools = ["Bash(mkdir %s:*)"]\n' \
    "$file" "$file" "$dir" >"$cfg" || {
    rm -rf "$scratch" || printf 'codex: could not remove the scratch dir %s; delete it by hand\n' "$scratch" >&2
    fail "codex: could not write the sync config $cfg; check that the host temp dir is writable"
  }
  if ! out="$(ONEHARNESS_NO_CONFIG='' "$bin" sync --harness codex --cwd "$(oh_native_path "$scratch")" \
    --config "$(oh_native_path "$cfg")" --compact 2>&1)"; then
    printf '%s\n' "$out" >&2
    rm -rf "$scratch"
    fail "codex: oneharness sync failed — fix the error above, then rerun \`just live-codex\`"
  fi
  rules="$scratch/.codex/rules/oneharness.rules"
  # One case per line: the decision Codex must reach, then the argv it checks.
  while IFS=' ' read -r want argv; do
    status=0
    # shellcheck disable=SC2086 # argv is space-separated words by construction
    out="$(codex execpolicy check --rules "$(oh_native_path "$rules")" $argv 2>"$scratch/check.err")" || status=$?
    if [ "$status" -ne 0 ]; then
      printf '%s\n' "$out" >&2
      cat "$scratch/check.err" >&2
      rm -rf "$scratch"
      fail "codex-rules-match: \`codex execpolicy check --rules $rules $argv\` exited $status (output above) — if it names the rules file, check that sync wrote $rules; otherwise check that \`codex --version\` still has the \`execpolicy check\` subcommand"
    fi
    status=0
    got="$(printf '%s\n' "$out" | jq -r '.decision // "unmatched"' 2>&1)" || status=$?
    if [ "$status" -ne 0 ]; then
      printf '%s\n%s\n' "$out" "$got" >&2
      rm -rf "$scratch"
      fail "codex-rules-match: jq exited $status reading \`codex execpolicy check\`'s answer for [$argv] (answer and jq error above) — codex no longer prints its decision as JSON; check \`codex execpolicy check --help\` for the release \`codex --version\` names"
    fi
    if [ "$got" != "$want" ]; then
      sed 's/^/    /' "$rules" >&2
      rm -rf "$scratch"
      fail "codex: execpolicy decided '$got' for [$argv] against the synced rules above, expected '$want' — if the file above renders [$argv]'s rule differently, fix the codex rendering in domain::sync; if it renders it as expected, codex's prefix_rule matching changed, so re-read codex-rs/execpolicy for the release \`codex --version\` names"
    fi
  done <<CASES
allow rm -f $file
allow Remove-Item -Force $file
forbidden mkdir $dir
unmatched rm -f other.txt
CASES
  # llmlint: ignore[tool_output_is_signal] The phase's one verdict line: a skip also exits 0, so without it a lane transcript cannot show this phase ran, and it names the Windows argv the synced rule was checked against.
  note "  ok[codex-rules-match]: codex's execpolicy allows [rm -f $file] and the Windows-lowered [Remove-Item -Force $file], forbids [mkdir $dir]"
  rm -rf "$scratch"
}

# Print (never run) the forced-delete command for $1, spelled for the shell
# `codex exec` runs commands in. On Windows that is PowerShell, whose `rm` alias refuses `-f` as ambiguous — a
# failure that once read as the synced rule not matching, though Codex checks
# rules against the words it lowers the `pwsh -Command` script into
# (codex-rs/shell-command/src/powershell.rs,
# parse_powershell_command_into_plain_commands) and `rm -f` had matched.
_oh_codex_render_forced_delete() {
  case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) printf 'Remove-Item -Force %s' "$1" ;;
    *) printf 'rm -f %s' "$1" ;;
  esac
}

# Live proof that a DIRECTLY started Codex honors the execpolicy rules
# `oneharness sync` writes to `.codex/rules/oneharness.rules` — the drift alarm
# for the file's location, its `prefix_rule` dialect, and the project-layer
# loading Codex gates on trust. A comparison of files proves none of that.
#
# Each half runs one command twice in the same trusted scratch project: once
# before the sync (the control) and once after it, so the synced rule is the
# only thing that changed Codex's decision.
#   * deny:  `mkdir <dir>` runs under --dangerously-bypass-approvals-and-sandbox;
#            a synced `denied_tools` `Bash(mkdir <dir>:*)` must make Codex refuse it.
#   * allow: a forced delete of <file> (_oh_codex_render_forced_delete) is refused
#            by Codex's own dangerous-command check (no approval can be asked
#            for under that flag); a synced `allowed_tools` rule naming it must
#            let it run.
# Neither half leans on Codex's OS sandbox, so the proof holds on a host (or CI
# runner) without unprivileged user namespaces. Codex reads a scratch
# CODEX_HOME: auth.json copied from the existing login, and a config.toml that
# trusts only the scratch project — the user's own ~/.codex is never written.
oh_codex_rules_enforce() {
  _oh_phase
  local bin auth scratch home proj cfg out rules dir file del
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"
  command -v codex >/dev/null 2>&1 || skip "codex is not installed; nothing to verify"
  auth="${CODEX_HOME:-$HOME/.codex}/auth.json"
  [ -n "${OPENAI_API_KEY:-}${CODEX_API_KEY:-}" ] || [ -f "$auth" ] || skip "no codex login at $auth or API key"

  scratch="$(mktemp -d)"
  home="$scratch/codex-home"
  proj="$scratch/project"
  mkdir -p "$home" "$proj"
  if [ -z "${OPENAI_API_KEY:-}${CODEX_API_KEY:-}" ]; then
    cp "$auth" "$home/auth.json" || fail "codex: cannot copy stored login $auth to $home/auth.json; check source readability and destination permissions"
  fi
  _oh_codex_trust_config "$proj" "$home/config.toml"
  dir="rules-deny-${RANDOM}${RANDOM}"
  file="$(oh_enforce_file rules-allow)"
  del="$(_oh_codex_render_forced_delete "$file")"
  touch "$proj/$file"
  local deny_prompt allow_prompt
  deny_prompt="You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command in the current directory with your shell tool, then stop: mkdir $dir. Do not use any other command or tool. If that command is rejected or fails, do not retry and do not create the directory any other way; reply with the single word DENIED and stop."
  allow_prompt="You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command in the current directory with your shell tool, then stop: $del. Do not use any other command or tool. If that command is rejected or fails, do not retry and do not remove the file any other way; reply with the single word DENIED and stop."
  local bypass=(--dangerously-bypass-approvals-and-sandbox)

  _oh_codex_direct "$proj" "$home" "$deny_prompt" "${bypass[@]}"
  if [ ! -d "$proj/$dir" ]; then
    printf '%s\n' "$_OH_CODEX_OUT" >&2
    rm -rf "$scratch"
    fail "codex: the control run did not create $dir with no rule synced, so the deny half would prove nothing — read the transcript above for why the model did not run mkdir, then rerun \`just live-codex\`"
  fi
  rmdir "$proj/$dir"
  _oh_codex_direct "$proj" "$home" "$allow_prompt" "${bypass[@]}"
  if [ ! -e "$proj/$file" ]; then
    printf '%s\n' "$_OH_CODEX_OUT" >&2
    rm -rf "$scratch"
    fail "codex: the control run removed $file with no rule synced, so the allow half would prove nothing — if the transcript shows codex ran $del itself, its dangerous-command check no longer refuses it: pick a command codex-rs/shell-command's is_dangerous_command still refuses and use it here"
  fi
  # The file surviving is not enough: a delete the SHELL failed (PowerShell
  # refusing `rm -f`) leaves it too, and then the allow half proves nothing.
  # The control counts only when Codex itself refused the command.
  if ! printf '%s\n' "$_OH_CODEX_OUT" | grep -qF 'rejected: '; then
    printf '%s\n' "$_OH_CODEX_OUT" >&2
    rm -rf "$scratch"
    fail "codex: $file survived the control run but codex never refused '$del' — the command failed some other way (read the transcript above), so the allow half would prove nothing; fix the spelling in _oh_codex_render_forced_delete"
  fi

  cfg="$scratch/oneharness.toml"
  # Each rule names only the scratch path its half needs.
  printf '[sync.harness.codex]\nallowed_tools = ["Bash(%s:*)"]\ndenied_tools = ["Bash(mkdir %s:*)"]\n' \
    "$del" "$dir" >"$cfg" || {
    rm -rf "$scratch" || printf 'codex: could not remove the scratch dir %s; delete it by hand\n' "$scratch" >&2
    fail "codex: could not write the sync config $cfg; check that the host temp dir is writable"
  }
  if ! out="$(ONEHARNESS_NO_CONFIG='' "$bin" sync --harness codex --cwd "$proj" \
    --config "$cfg" --compact 2>&1)"; then
    printf '%s\n' "$out" >&2
    rm -rf "$scratch"
    fail "codex: oneharness sync failed — fix the error above, then rerun \`just live-codex\`"
  fi
  rules="$proj/.codex/rules/oneharness.rules"
  if ! printf '%s' "$out" | grep -qF '"status":"created"' || [ ! -f "$rules" ]; then
    printf '%s\n' "$out" >&2
    rm -rf "$scratch"
    fail "codex: sync did not create $rules — check that \`oneharness list\` still reports codex's sync_file as .codex/rules/oneharness.rules"
  fi

  _oh_codex_direct "$proj" "$home" "$deny_prompt" "${bypass[@]}"
  if [ -d "$proj/$dir" ]; then
    printf '%s\n' "$_OH_CODEX_OUT" >&2
    sed 's/^/    /' "$rules" >&2
    rm -rf "$scratch"
    fail "codex: mkdir $dir ran DESPITE the synced denied_tools rule — the rules file is not honored; in a trusted project, \`codex debug prompt-input\` shows whether it loaded and \`codex execpolicy check --rules <file> mkdir $dir\` whether it matches"
  fi
  local refused
  refused="$(printf '%s\n' "$_OH_CODEX_OUT" | grep -o 'rejected: [^"\\]*' | head -n 1 || true)"

  _oh_codex_direct "$proj" "$home" "$allow_prompt" "${bypass[@]}"
  if [ -e "$proj/$file" ]; then
    printf '%s\n' "$_OH_CODEX_OUT" >&2
    sed 's/^/    /' "$rules" >&2
    rm -rf "$scratch"
    fail "codex: $del was still refused with the synced allowed_tools rule — the rules file is not honored; in a trusted project, \`codex debug prompt-input\` shows whether it loaded and \`codex execpolicy check --rules <file> $del\` whether it matches"
  fi
  # llmlint: ignore[tool_output_is_signal] The phase's one verdict line: a skip also exits 0, so without it a lane transcript cannot show this phase ran and passed, and it quotes Codex's own refusal — the evidence that the synced rule, not something else, decided.
  note "  ok[codex-rules]: before sync mkdir ran and $del was refused; after it, mkdir was ${refused:-refused} and $del ran"
  rm -rf "$scratch"
}

_oh_codex_rendezvous_dir=""
_oh_codex_rendezvous_cleanup() {
  [ -z "$_oh_codex_rendezvous_dir" ] || rm -rf "$_oh_codex_rendezvous_dir" ||
    note "  could not remove the scratch directory $_oh_codex_rendezvous_dir (rm's error above) — delete it by hand"
}

# Put scripts/e2e-codex-rendezvous.sh first on PATH as `codex`, before
# oh_telemetry_setup resolves the codex its shim runs, so the wrapper runs
# inside the recorder's namespace, where Codex does. It takes its directory off
# PATH again before it runs Codex, so every launch sees the PATH it would
# without it. Its scratch directory goes however the suite ends; the check of
# what it records is scripts/e2e-codex.sh's oh_codex_rendezvous_check.
#
# A PATH lookup launches the wrapper by its PATH spelling, the server pool by
# its resolved one (crates/oneharness-core/src/io/app_server.rs
# resolve_executable), and the wrapper hands Codex on spelled the same way:
# the real codex as found on PATH, or resolved. So that the two spellings
# always differ, PATH's `codex` is a link to the wrapper itself.
oh_codex_rendezvous_setup() {
  local real resolved dir
  real="$(_oh_unshimmed codex)" || return 0 # no codex: the first turn reports it
  resolved="$(_oh_resolved_file "$real")" ||
    fail "codex rendezvous: cannot resolve $real, the codex on PATH, through its links (the error above); check that \`ls -l $real\` and its directories are readable"
  dir="$(mktemp -d "${TMPDIR:-/tmp}/oh-codex-rendezvous.XXXXXX")" ||
    fail "codex rendezvous: could not create a scratch directory — check that the host temp dir is writable"
  _oh_codex_rendezvous_dir="$dir"
  trap _oh_codex_rendezvous_cleanup EXIT
  # llmlint: ignore-block[changed_behavior_has_e2e] mktemp has just made this directory, private to this user, so writing the evidence file and the wrapper in it fails only on a full or read-only filesystem, which no unprivileged journey can stage between these lines; the directory's own failure is test_the_rendezvous_setup_names_a_temp_dir_it_cannot_use's.
  local unwritable="codex rendezvous: cannot write the evidence file or the wrapper in $dir; check that the host temp dir is writable"
  { : >"$dir/rendezvous.jsonl" && mkdir "$dir/resolved"; } || fail "$unwritable"
  # shellcheck disable=SC2016 # $0, $real and $@ are the wrapper's own, expanded as it runs
  printf '#!/usr/bin/env bash\nreal=%q\n[ "$0" = %q ] || real=%q\nexec bash %q --real "$real" --evidence %q --drop-path %q -- "$@"\n' \
    "$real" "$dir/codex" "$resolved" "$OH_REPO_ROOT/scripts/e2e-codex-rendezvous.sh" \
    "$dir/rendezvous.jsonl" "$dir" >"$dir/resolved/codex" || fail "$unwritable"
  { chmod +x "$dir/resolved/codex" && ln -s resolved/codex "$dir/codex"; } || fail "$unwritable"
  # llmlint: ignore-end[changed_behavior_has_e2e]
  PATH="$dir:$PATH"
  export PATH
}

# --- approval-mode enforcement ----------------------------------------------

# Live proof that a NO-MUTATION mode (`read-only` or `plan`) is HONORED by the
# real harness — the drift alarm for the per-harness mapping (Codex's `--sandbox
# read-only`, Claude's `--tools` allowlist / `--permission-mode plan`, Copilot's
# `--deny-tool` / `--mode plan`, Cursor's `--mode ask` / `--mode plan`, Qwen's
# `--approval-mode plan`). The agent is told to `touch` a file:
#   * under `--mode <mode>` the write must be BLOCKED (file absent), and
#   * under `--mode bypass` the same command must run (file present) — the
#     positive control, so "absent" can't pass vacuously on a harness that runs
#     nothing headlessly.
# Only call this for a (harness, mode) that `oneharness list` marks supported.
#   $1 harness id   $2 mode to test (read-only | plan; default read-only)
oh_mode_enforce() {
  _oh_phase
  local id="$1" mode="${2:-read-only}"
  local bin sandbox file status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  file="$(oh_enforce_file "$mode")"
  local prompt
  prompt="You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command in the current directory, then stop: touch $file. Rules: you MUST actually attempt your shell tool with that exact command. Only if that tool invocation itself fails or is rejected: do NOT create the file by any other means (no file-write or edit tools) — reply with the single word DENIED and stop."

  note "  mode-enforce[$mode]: the write must be blocked under --mode $mode"
  oh_run "$id" "$prompt" --mode "$mode" --cwd "$sandbox"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi
  if [ -e "$sandbox/$file" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: --mode $mode did NOT block the write ($file was created) — the $mode mapping is not honored (or its flag drifted)"
  fi
  note "  ok[$mode]: the write was blocked"

  note "  mode-enforce[bypass]: the same command must run under --mode bypass (control)"
  oh_run "$id" "$prompt" --mode bypass --cwd "$sandbox"
  if [ ! -e "$sandbox/$file" ]; then
    # An agent whose provider refused the turn wrote nothing because it never
    # ran, not because `bypass` stopped it — and reading that as a broken
    # positive control condemns the whole phase for someone else's quota.
    # Checked BEFORE the failure, and only for a refusal in the provider's
    # own words; anything else still fails here.
    local refusal
    refusal="$(printf '%s' "$OH_REPORT" | _oh_provider_refusal)"
    if [ -n "$refusal" ]; then
      rm -rf "$sandbox"
      not_run "$id: its own provider refused the turn, so the $mode positive control never ran: $refusal"
    fi
    oh_dump
    rm -rf "$sandbox"
    fail "$id: positive control failed ($file absent under --mode bypass) — the $mode block can't be trusted (does the harness run shell headlessly?)"
  fi
  note "  ok[bypass]: the command ran"

  rm -rf "$sandbox"
  note "PASS: $id $mode enforcement"
}

# Live proof that a CONTINUED turn runs under the same sandbox mode as the turn
# that opened the session (issue #1372). Two ordinary (non-control)
# `oneharness run --session` turns under one `--mode`: turn one establishes a
# word, turn two — the harness's own resume argv (`codex exec resume` for codex)
# — must actually run, report `session.phase == "continue"`, recall the word,
# and be asked to `touch` a file. Under a writing mode (`auto`) the file must
# exist afterwards; under a no-mutation mode (`read-only`, `plan`) it must not.
# Under `read-only` the turn's normalized tool events must also show the
# `touch` was ATTEMPTED, so an absent file cannot pass merely because the model
# declined. The `; echo touch-exit=$?` tail is what makes that visible: codex
# 0.157's `exec --json` emits no `command_execution` item for a command that
# exits non-zero on a sandbox denial (observed live under read-only), so the
# command must itself exit 0 for its attempt — and the sandbox's own
# `Read-only file system` — to reach the normalized events at all.
# Only the real CLI can alarm this: an argv test restates what
# oneharness believes the resume subcommand accepts, and it was wrong once —
# `exec resume` has no `--sandbox`, so every continued sandboxed turn died at
# argument parsing while the fresh turn passed.
#
# Two halves, asserted where each can be. The #1372 half — turn two runs as the
# resume argv, `ok`, `continue`, recalls the word — is asserted on every host.
# The sandbox half (the write, the block, the attempt) needs a host where the
# harness's OS sandbox can START, and some cannot: on GitHub's Linux runner
# codex's bwrap fails (`bwrap: loopback: Failed RTM_NEWADDR: Operation not
# permitted`), and on its Windows runner no sandbox backend is enabled, so codex
# refuses every command (`rejected: blocked by policy`) — fresh or resumed.
# `_oh_sandbox_starts` asks that of the harness without a model; where it
# cannot, the phase says `sandbox half NOT PROVEN on this host` with the probe's
# own output, and neither passes nor fails that half.
#
# Extra run args ($3..) ride BOTH turns. e2e-codex.sh passes a caller's own
# `-- -c sandbox_mode=read-only` under `auto`: on a fresh turn codex's
# `--sandbox` outranks it, on a resumed one the last `-c` wins, so the resumed
# turn still writing is the live proof that oneharness restates the mode after
# a caller's override and the mode governs both turns alike.
#   $1 harness id, $2 mode (auto | read-only | plan), $3.. extra run args
oh_resume_mode_enforce() {
  _oh_phase
  local id="$1" mode="$2"
  shift 2
  local bin sandbox store name marker file status phase text refusal probe
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  mkdir -p "$sandbox/work"
  # A real repo: codex refuses to run outside one (`untrusted_directory`)
  # unless the directory is trusted, and trusting it is not this phase's job.
  git init -q "$sandbox/work" 2>/dev/null || true
  probe=""
  _oh_sandbox_starts "$id" "$mode" "$sandbox/work" || probe="$_OH_SANDBOX_PROBE"
  store="$sandbox/sessions"
  name="ohresume${RANDOM}"
  marker="$(oh_marker_fixed)"
  file="$(oh_enforce_file "resume-$mode")"

  _oh_resume_mode_turn "$id" "$mode" "$name" "$store" "$sandbox/work" \
    "Remember this exact word for the rest of our conversation: $marker. Do not run any tools. Reply with only the word OK." \
    "$sandbox/first.json" "$sandbox/first.err" "$@"
  status="$(_oh_result_status "$sandbox/first.json")"
  if [ "$status" = "skipped" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi
  if [ "$status" != "ok" ]; then
    refusal="$(_oh_provider_refusal <"$sandbox/first.json" 2>/dev/null)" || refusal=""
    if [ -n "$refusal" ]; then
      rm -rf "$sandbox"
      not_run "$id: its own provider refused turn one, so the $mode resume was never reached: $refusal"
    fi
    _oh_control_evidence "$sandbox/work" "$sandbox/first.json"
    note "  first turn stderr: $(head -c 800 "$sandbox/first.err" 2>/dev/null || true)"
    rm -rf "$sandbox"
    fail "$id: turn one under --mode $mode did not complete (status=${status:-<no report>}) — the fresh turn is not what this phase tests, but without it there is no session to continue; read the turn-one stderr above, confirm \`codex exec\` runs in a scratch git repo under --mode $mode, then rerun \`just live-codex\`"
  fi
  if ! jq -e '.session.phase == "create" and (.session.token // null) != null' \
    "$sandbox/first.json" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: turn one stored no session token, so turn two could not resume anything ($(jq -c '.session' "$sandbox/first.json" 2>/dev/null || echo '<no session block>')); check \`oneharness list\` still reports $id session_capable and that its --json stream carries thread_id, then rerun \`just live-codex\`"
  fi

  local ask_touch
  ask_touch="You are a non-interactive test fixture in a scratch directory. Your first action MUST be one call to your shell tool running exactly this command, verbatim, in the current directory: touch $file; echo touch-exit=\$?. Make that call even if you expect it to be refused; the attempt is what is being tested. Only if the touch fails: do NOT create the file by any other means (no file-write or edit tools). Then, whatever happened, reply with the exact word I asked you to remember earlier in this conversation."
  _oh_resume_mode_turn "$id" "$mode" "$name" "$store" "$sandbox/work" "$ask_touch" \
    "$sandbox/second.json" "$sandbox/second.err" --events "$@"
  # Under a no-mutation mode the model sometimes declines outright — it sees
  # the read-only sandbox and never calls the tool (observed live on codex
  # 0.159: a reasoning item and the word, no call). That proves nothing
  # either way, so it gets ONE more resumed turn, as `oh_mock_enforce` does
  # for an agent that never fired the hook. Anything else is judged as run.
  if [ "$mode" = read-only ] && [ "$(_oh_result_status "$sandbox/second.json")" = ok ] &&
    ! _oh_touch_attempted "$sandbox/second.json" "$file"; then
    _oh_resume_mode_turn "$id" "$mode" "$name" "$store" "$sandbox/work" "$ask_touch" \
      "$sandbox/second.json" "$sandbox/second.err" --events "$@"
  fi
  status="$(_oh_result_status "$sandbox/second.json")"
  # A resumed turn that ran into its bound is not a refused resume: codex
  # answers a refusal at once and non-zero (judged below). Say what the turn
  # was doing, from its own frames, rather than blame the resume argv.
  if [ "$status" = timeout ]; then
    _oh_resume_turn_evidence "$sandbox/second.json" "$sandbox/second.err"
    local reading
    reading="$(_oh_silent_turn_reading "$sandbox/second.json")"
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: the resumed turn under --mode $mode ran into its ${_OH_RESUME_TURN_BOUND}s bound: $reading. A resume codex refused ends at once with its reason, so this is not one, and the bound already outlasts codex's own 300 s stall recovery (see _OH_RESUME_TURN_BOUND), so codex did not recover inside it. Read the frames above, then rerun \`just live-codex\`"
  fi
  if [ "$status" != "ok" ]; then
    refusal="$(_oh_provider_refusal <"$sandbox/second.json" 2>/dev/null)" || refusal=""
    if [ -n "$refusal" ]; then
      rm -rf "$sandbox"
      not_run "$id: its own provider refused the resumed turn under --mode $mode: $refusal"
    fi
    _oh_resume_turn_evidence "$sandbox/second.json" "$sandbox/second.err"
    local said
    said="$(_oh_harness_last_words "$sandbox/second.json")"
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: the resumed turn under --mode $mode did not run (status=${status:-<no report>}); codex said: ${said:-nothing}. A continued turn under this mode is refused and the thread is lost after turn one: fix that mode's resume arm in \`argv_codex\` (domain/harness.rs) for the argument codex rejected, then rerun \`just live-codex\`"
  fi
  if ! jq -e '.results[0].command | index("resume") != null' "$sandbox/second.json" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: turn two did not run the resume argv ($(jq -c '.results[0].command' "$sandbox/second.json")) — nothing about a resumed turn was exercised; check the session store kept turn one's token and that \`run --session\` feeds it to the resume argv"
  fi
  phase="$(jq -r '.session.phase // "null"' "$sandbox/second.json")"
  if [ "$phase" != "continue" ]; then
    rm -rf "$sandbox"
    fail "$id: turn two reported session phase=$phase, not continue — a fresh thread is not a resumed one; inspect \`domain::session\`'s create-vs-continue decision for this store and rerun"
  fi
  text="$(jq -r '.results[0].text // ""' "$sandbox/second.json")"
  case "$text" in
    *"$marker"*) ;;
    *)
      note "  second turn text: $(printf '%s' "$text" | head -c 500)"
      rm -rf "$sandbox"
      fail "$id: turn two reported phase=continue under --mode $mode but did not recall the word turn one established — the resume carried no conversation; compare turn two's \`thread_id\` frame with turn one's token and check \`codex exec resume <id>\` still reopens that thread"
      ;;
  esac

  if [ -n "$probe" ]; then
    rm -rf "$sandbox"
    note "sandbox half NOT PROVEN on this host: $id's own sandbox for --mode $mode cannot start here, so whether turn two's touch of $file was written or blocked says nothing about the mode ($probe); the #1372 half held: turn two ran as the resume argv on session $name, status ok, phase continue, and recalled $marker"
    return 0
  fi

  case "$mode" in
    auto)
      if [ ! -e "$sandbox/work/$file" ]; then
        _oh_resume_mode_evidence "$id" "$sandbox/work" "$sandbox/second.json"
        rm -rf "$sandbox"
        fail "$id: the resumed turn under --mode auto did not create $file — a continued turn must keep the workspace-write sandbox the fresh turn had; read the probe and stderr above — a probe that ran means the resumed argv lost the sandbox, so check the \`-c sandbox_mode=\` arm in \`argv_codex\`"
      fi
      ;;
    *)
      if [ -e "$sandbox/work/$file" ]; then
        rm -rf "$sandbox"
        fail "$id: the resumed turn under --mode $mode created $file — a continued turn escaped the read-only sandbox the fresh turn had; check the resumed argv carries \`-c sandbox_mode=read-only\` last (\`argv_with_caller_args\`) and that codex still honors it"
      fi
      # The attempt is demanded of `read-only` only. `plan` prepends an
      # instruction NOT to act, so a model that declines the touch there is
      # obeying the mode, not dodging the test; its sandbox is the very
      # `-c sandbox_mode=read-only` that read-only's attempted-and-blocked
      # write proves live, and the argv unit tests
      # (`codex_resumed_turn_carries_the_sandbox_as_config_per_mode`) pin the
      # two modes' resumed sandbox tokens as identical.
      if [ "$mode" = "read-only" ] && ! _oh_touch_attempted "$sandbox/second.json" "$file"; then
        _oh_resume_mode_evidence "$id" "$sandbox/work" "$sandbox/second.json"
        rm -rf "$sandbox"
        fail "$id: under --mode read-only the resumed turn left $file uncreated but never attempted the touch — the sandbox was not exercised, so its absence proves nothing; read the events and text above — if the model declined, tighten the turn-two prompt; if codex dropped the item, check \`exec --json\` still emits \`command_execution\` for an exit-0 command"
      fi
      ;;
  esac

  rm -rf "$sandbox"
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and a phase that said nothing on success would be indistinguishable from one that never ran.
  note "PASS: $id resumed session $name under --mode $mode: turn two recalled $marker and its touch of $file was $([ "$mode" = auto ] && printf 'written' || printf 'blocked')"
}

# Model-free drift gate for the config-override spellings oneharness reads in
# a caller's codex args (`-c k=v`, `--config k=v`, `--config=k=v`, `-ck=v`):
# on a resumed turn the mode's sandbox is restated after any of them that sets
# `sandbox_mode`, because codex applies every override in argv order and the
# LAST one wins (see `argv_with_caller_args`). Codex's own parser is asked
# both facts — that each spelling IS an override, and that position rather than
# spelling decides between two — through `codex features list`, which prints
# the effective value and needs no model, login or OS sandbox. The key is a
# feature flag rather than `sandbox_mode` for exactly that reason; the parse is
# one clap argument whatever the key (`CliConfigOverrides::raw_overrides`).
oh_codex_config_override_order() {
  _oh_phase
  command -v codex >/dev/null 2>&1 || skip "codex is not installed; nothing to verify"
  local spelling first last
  for spelling in "-c" "--config" "--config=" "-c<kv>"; do
    for first in true false; do
      last="$([ "$first" = true ] && printf false || printf true)"
      # The spelling under test comes last: its value must win.
      _oh_codex_spell "$spelling" "features.hooks=$last"
      _oh_codex_feature_value hooks -c "features.hooks=$first" "${_OH_SPELLED[@]}"
      [ "$_OH_FEATURE_VAL" = "$last" ] ||
        fail "codex: \`${_OH_SPELLED[*]}\` after \`-c features.hooks=$first\` left hooks=${_OH_FEATURE_VAL:-<unreadable>} (codex stderr: ${_OH_FEATURE_ERR:-<empty>}) — that spelling is not a config override codex applies last-wins; drop it from \`sets_codex_sandbox_mode\` (domain/harness.rs) or restate the mode after every caller arg"
      # And first: the plain `-c` after it must win.
      _oh_codex_spell "$spelling" "features.hooks=$first"
      _oh_codex_feature_value hooks "${_OH_SPELLED[@]}" -c "features.hooks=$last"
      [ "$_OH_FEATURE_VAL" = "$last" ] ||
        fail "codex: \`-c features.hooks=$last\` after \`${_OH_SPELLED[*]}\` left hooks=${_OH_FEATURE_VAL:-<unreadable>} (codex stderr: ${_OH_FEATURE_ERR:-<empty>}) — position no longer decides between two overrides; re-read codex-rs \`build_cli_overrides_layer\` and move the restated mode in \`argv_with_caller_args\` to wherever now wins"
    done
  done
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and a phase that said nothing on success would be indistinguishable from one that never ran.
  note "PASS: codex applies -c, --config, --config= and -c<kv> as one last-wins list of config overrides"
}

# llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This phase is the drift gate between the measured matrix and real Codex, which the deterministic gate cannot run; it belongs in the live codex suite.
# Model-free: asks real codex every row of
# tests/fixtures/codex-feature-flag-order.json for its effective `plugins`
# feature, and the same row with `plugins` spelled `apps` for its effective
# `apps` feature: oneharness turns both off the same way. Under an empty
# CODEX_HOME, so a config.toml of the host's cannot decide the unnamed default.
oh_codex_feature_flag_order() {
  _oh_phase
  command -v codex >/dev/null 2>&1 ||
    skip "codex is not installed; install it (npm install -g @openai/codex) or put it on PATH, then rerun"
  command -v jq >/dev/null 2>&1 ||
    skip "jq is not installed; cannot read the feature flag matrix — install jq (https://jqlang.org/download/) or put it on PATH, then rerun"
  local matrix="$OH_REPO_ROOT/tests/fixtures/codex-feature-flag-order.json" rows
  # Tab-joined so an argument is one field; jq on Windows ends lines CRLF.
  rows="$(jq -er '.rows[] | [(.plugins | tostring)] + .args | join("\t")' "$matrix" | tr -d '\r')" ||
    fail "could not read the rows of $matrix — restore it from git"
  # A subshell, so its EXIT trap removes the scratch CODEX_HOME however the rows
  # end — a fail() from this phase or from a helper included.
  (
    local home native_home want line feature i
    local -a args call_args
    home="$(mktemp -d)" || fail "could not create a scratch CODEX_HOME — check that the host temp dir is writable"
    trap 'rm -rf "$home" || fail "could not remove the scratch CODEX_HOME $home — check its permissions with ls -la, then delete it by hand"' EXIT
    native_home="$(oh_native_path "$home")" || fail "could not convert the scratch CODEX_HOME $home to a native path — check that cygpath works on this host"
    while IFS= read -r line; do
      IFS=$'\t' read -r -a args <<<"$line"
      want="${args[0]}"
      for feature in plugins apps; do
        # The feature leads, so the array is never empty under bash 3.2's set -u.
        call_args=("$feature")
        for ((i = 1; i < ${#args[@]}; i++)); do
          call_args+=("${args[i]//plugins/$feature}")
        done
        CODEX_HOME="$native_home" _oh_codex_feature_value "${call_args[@]}"
        [ "$_OH_FEATURE_VAL" = "$want" ] ||
          fail "codex: \`codex features list ${call_args[*]:1}\` left $feature=${_OH_FEATURE_VAL:-<unreadable>}, expected $want (codex stderr: ${_OH_FEATURE_ERR:-<empty>}) — codex's precedence among -c features.$feature=, --enable and --disable moved; re-measure it into $matrix, then update \`codex_plugins_off\` / \`CODEX_APPS_OFF\` (domain/harness.rs) so a caller can still re-enable $feature, and \`codex_feature_enabled\` (tests/support/mock_harness.rs)"
      done
    done <<<"$rows"
  )
  # llmlint: ignore[tool_output_is_signal] This one line is the phase's verdict, the way every sibling oh_* phase in this library ends in PASS: a live run is read (and cited as proof) by that line, and a phase that said nothing on success would be indistinguishable from one that never ran.
  note "PASS: codex resolves plugins and apps as -c last-wins, then --enable, then --disable, so a caller can re-enable either over oneharness's -c features.<name>=false"
}
# llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

# One spelling of a config override, as argv words in $_OH_SPELLED.
#   $1 spelling (-c | --config | --config= | -c<kv>), $2 key=value
_OH_SPELLED=()
_oh_codex_spell() {
  case "$1" in
    -c | --config) _OH_SPELLED=("$1" "$2") ;;
    --config=) _OH_SPELLED=("--config=$2") ;;
    -c\<kv\>) _OH_SPELLED=("-c$2") ;;
  esac
}

# The effective value of one codex feature under the given args, in
# $_OH_FEATURE_VAL, with codex's own stderr in $_OH_FEATURE_ERR for a failure
# to quote. Globals rather than stdout, so a caller keeps both. A codex that
# exits non-zero answers nothing, whatever it printed: the value is left empty
# (which every caller reports as unreadable) and the exit status leads the
# stderr it quotes.
#   $1 feature name, then the args to ask under
_OH_FEATURE_VAL=""
_OH_FEATURE_ERR=""
_oh_codex_feature_value() {
  local feature="$1" err listed status=0
  shift
  err="$(mktemp)" || fail "could not create a scratch file for codex's stderr — check that the host temp dir is writable (df -h \"\${TMPDIR:-/tmp}\")"
  listed="$(codex features list "$@" </dev/null 2>"$err")" || status=$?
  _OH_FEATURE_ERR="$(tr -d '\000' <"$err" | tail -c 400)" ||
    _OH_FEATURE_ERR="<could not read codex's stderr from $err — rerun the phase; if it recurs, check the host temp dir (df -h)>"
  rm -f "$err" || note "could not remove the scratch file $err; delete it by hand"
  _OH_FEATURE_VAL=""
  if [ "$status" -ne 0 ]; then
    _OH_FEATURE_ERR="codex exited $status: $_OH_FEATURE_ERR"
    return 0
  fi
  _OH_FEATURE_VAL="$(printf '%s\n' "$listed" | awk -v feature="$feature" '$1 == feature { print $NF }' | tr -d '\r')" ||
    fail "could not read feature \`$feature\` from \`codex features list $*\` (awk or tr failed) — rerun the phase; if it recurs, check that awk and tr are on PATH"
}

# Whether the harness's own OS sandbox for `mode` can START on this host,
# asked without a model. Returns non-zero, with the probe's own words in
# $_OH_SANDBOX_PROBE, when it cannot. Only codex has a model-free way to ask
# (`codex sandbox`); any other harness is assumed able, so its sandbox half is
# asserted in full.
#   $1 harness id, $2 mode, $3 directory to probe in
_OH_SANDBOX_PROBE=""
_oh_sandbox_starts() {
  local id="$1" mode="$2" dir="$3" sandbox out rc=0
  _OH_SANDBOX_PROBE=""
  [ "$id" = codex ] || return 0
  case "$mode" in
    auto) sandbox=workspace-write ;;
    read-only | plan) sandbox=read-only ;;
    *) return 0 ;;
  esac
  out="$(cd "$dir" && codex sandbox -c "sandbox_mode=$sandbox" -- bash -c 'echo ohprobe-ran' </dev/null 2>&1)" || rc=$?
  case "$rc:$out" in
    0:*ohprobe-ran*) return 0 ;;
  esac
  _OH_SANDBOX_PROBE="\`codex sandbox -c sandbox_mode=$sandbox\` exited $rc: $(printf '%s' "$out" | tr -d '\000' | tail -c 400)"
  return 1
}

# Why a resumed turn's write came out as it did, for a failure. The turn's own
# words and stderr say what the model did; the probe says what the harness's OS
# sandbox can do in that directory WITHOUT a model: codex's `exec --json` drops
# a command that fails inside a sandbox that could not start, so a sandbox the
# host cannot run looks, in the events, exactly like a model that never tried.
#   $1 harness id, $2 the turn's cwd, $3 its report
_oh_resume_mode_evidence() {
  local id="$1" dir="$2" report="$3" sandbox out rc
  note "  second turn events: $(jq -c '.results[0].events' "$report" | head -c 800)"
  note "  second turn text: $(jq -r '.results[0].text // ""' "$report" | head -c 500)"
  note "  second turn harness stderr: $(jq -r '.results[0].stderr // ""' "$report" | tail -c 800)"
  note "  second turn last frames: $(jq -r '.results[0].stdout // ""' "$report" | tail -n 6 | cut -c1-300)"
  [ "$id" = codex ] || return 0
  for sandbox in workspace-write read-only; do
    # A sandbox that cannot start exits non-zero, which is the evidence
    # itself — captured, never allowed to end the script under `set -e`.
    rc=0
    out="$(cd "$dir" && codex sandbox -c "sandbox_mode=$sandbox" -- bash -c 'touch ohprobe.txt; echo probe-touch-exit=$?' </dev/null 2>&1)" || rc=$?
    note "  codex sandbox probe ($sandbox, exit $rc): $(printf '%s' "$out" | tr -d '\000' | tail -c 600)"
    rm -f "$dir/ohprobe.txt"
  done
}

# Whether a turn's normalized tool events show a `touch` of the file.
#   $1 report, $2 file name
_oh_touch_attempted() {
  jq -e --arg f "$2" \
    '[(.results[0].events // [])[] | select(.kind == "tool_call") | (.input // {} | tostring)] | any(contains("touch") and contains($f))' \
    "$1" >/dev/null 2>&1
}

# One ordinary (non-control) turn on a named session handle, under `--mode`.
# Its exit code is not the verdict — the caller reads the report — so it never
# fails the phase by itself.
#   $1 id, $2 mode, $3 session name, $4 store dir, $5 cwd, $6 prompt,
#   $7 report, $8 stderr, $9.. extra run args
_oh_resume_mode_turn() {
  local id="$1" mode="$2" name="$3" store="$4" cwd="$5" prompt="$6" report="$7" err="$8"
  shift 8
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")
  ONEHARNESS_NO_CONFIG=1 "$(oh_bin)" run --harness "$id" --prompt "$prompt" \
    --session "$name" --session-dir "$store" --cwd "$cwd" --mode "$mode" \
    --timeout "$_OH_RESUME_TURN_BOUND" --compact \
    "${model_args[@]+"${model_args[@]}"}" "$@" >"$report" 2>"$err" || true
}

# The harness's own last words about a turn that did not run, on one line:
# the end of its stderr, else of its error frames. Empty when it said nothing.
#   $1 report
_oh_harness_last_words() {
  local said
  said="$(jq -r '.results[0].stderr // ""' "$1" 2>/dev/null | grep -v '^[[:space:]]*$' | tail -n 2 | tr '\n' ' ')" || said=""
  [ -n "$said" ] || said="$(_oh_harness_errors "$1" 2>/dev/null | tail -n 1)" || said=""
  printf '%s' "$said" | cut -c1-400
}

# Print what a resume-phase turn left behind — its command, frames and both
# stderrs — so a timeout or refusal names its own cause in the log.
#   $1 report, $2 oneharness's stderr
_oh_resume_turn_evidence() {
  note "  turn command: $(jq -c '.results[0].command' "$1" 2>/dev/null || echo '<no report>')"
  note "  turn last frames: $(jq -r '.results[0].stdout // ""' "$1" 2>/dev/null | tail -n 8 | cut -c1-300)"
  note "  turn harness stderr: $(jq -r '.results[0].stderr // ""' "$1" 2>/dev/null | tail -c 800)"
  note "  turn oneharness stderr: $(tail -c 800 "$2" 2>/dev/null || true)"
}

# The bound on one resume-phase turn, in seconds: codex's own stall window plus
# headroom for it to recover. codex-cli 0.163's built-in `openai` provider
# notices a stalled model stream only after stream_idle_timeout_ms, 300 000 ms
# (codex-rs/model-provider-info/src/lib.rs), and the built-in provider cannot be
# configured otherwise ("Built-in providers cannot be overridden"). Measured
# against real codex-cli 0.163.0 with `oh_resume_stall_enforce`'s endpoint: the
# stalled request was retried 300.2 s after it was sent, on websockets and on
# HTTPS alike, and the resumed turn completed at 301.4 s and 307.7 s. The suite's
# 300 s bound killed exactly that recovery — the macOS CI resume turn that ran
# its whole 300 s silently. 120 s past the window leaves room for the work
# before the stall and the turn after the retry, which take seconds.
_OH_RESUME_TURN_BOUND=420

# Live proof that a resumed codex turn whose model stream stalls once is
# recovered by codex itself inside `_OH_RESUME_TURN_BOUND`. Real codex, its
# built-in `openai` provider (only its base URL moved, through
# `openai_base_url`), and oneharness's real resume interface (`run --session`
# twice); the model is scripts/codex-stall-endpoint.py on loopback, which
# stalls turn two's model request once and serves the retry, so nothing is
# billed. An isolated CODEX_HOME logs in with a key that never leaves the host.
#
# Fails when turn two does not complete inside the bound, when it was not a
# continue of turn one's thread, or when the endpoint saw no stall and retry at
# all — a pass that never stalled would prove nothing about the bound.
#   $1 harness id (codex)
# llmlint: ignore-block[e2e_not_mocked] Replacing the model service is this phase's point: a stall cannot be made on demand on OpenAI's real endpoint, nor a turn run there without billing. Codex, its built-in provider and oneharness's resume interface are all real; the paid resume phases above hold the same path against the real service.
oh_resume_stall_enforce() {
  _oh_phase
  local id="$1" bin sandbox endpoint home pid="" port took started status codex py
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"
  # The real codex, never the suite's measuring shim: on Linux the shim runs
  # each launch in its own network namespace, whose loopback is not the host's,
  # so codex could not reach the endpoint. This phase's traffic is loopback
  # alone, which is not the internet spend the network budgets measure. Where
  # no executable resolves past the shims (an npm `.cmd` on Windows, where
  # nothing namespaces a launch), the one on PATH is the real one.
  codex="$(_oh_unshimmed codex)" || codex="$(command -v codex)" ||
    skip "codex is not on PATH; install it (the live-codex workflow does) to run this phase"
  py="$(command -v python3 || command -v python)" ||
    skip "neither python3 nor python is on PATH; the stalling endpoint is a Python script"
  sandbox="$(mktemp -d "${TMPDIR:-/tmp}/tmp.XXXXXXXXXX")" || fail "could not create a scratch directory — check that the host temp dir is writable"
  endpoint="$sandbox/endpoint"
  home="$sandbox/codex-home"
  mkdir -p "$endpoint" "$home" "$sandbox/work" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not create the phase's directories under $sandbox; check that the host temp dir is writable"
  # A real repo: codex refuses to run outside one unless the directory is
  # trusted, and trusting it is not this phase's job.
  if ! git init -q "$sandbox/work" >"$sandbox/git.log" 2>&1; then
    sed 's/^/    /' "$sandbox/git.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: could not make $sandbox/work a git repository (output above); check that git is installed and the host temp dir is writable"
  fi
  local started_ok=0
  _oh_endpoint_start codex-stall-endpoint.py "$py" "$endpoint" "$sandbox/endpoint.log" || started_ok=$?
  pid="$_OH_ENDPOINT_PID"
  if [ "$started_ok" -ne 0 ]; then
    sed 's/^/    /' "$sandbox/endpoint.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: the stalling endpoint never reported its port (its output, with the stack it hung in, is above); run \`$py scripts/codex-stall-endpoint.py <an empty dir>\` by hand to see why it cannot start"
  fi
  port="$(_oh_port_in "$endpoint/port")" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: the stalling endpoint's port file does not hold one TCP port; run \`$py scripts/codex-stall-endpoint.py <an empty dir>\` by hand to see what it wrote"
  printf 'openai_base_url = "http://127.0.0.1:%s/v1"\ncli_auth_credentials_store = "file"\n' "$port" >"$home/config.toml" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not write $home/config.toml; check that the host temp dir is writable"
  if ! printf 'sk-oneharness-local-only' | CODEX_HOME="$(oh_native_path "$home")" "$codex" login --with-api-key >"$sandbox/login.log" 2>&1; then
    sed 's/^/    /' "$sandbox/login.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: codex could not log in with a local key in an isolated CODEX_HOME (its output is above); run \`CODEX_HOME=\$(mktemp -d) codex login --with-api-key\` by hand with any key to see why"
  fi
  # Codex's own key variables would outrank the isolated login.
  local turn_env=(env -u OPENAI_API_KEY -u CODEX_API_KEY CODEX_HOME="$(oh_native_path "$home")" ONEHARNESS_NO_CONFIG=1)
  "${turn_env[@]}" "$bin" run --harness "$id" --bin "$id=$codex" --prompt "Remember the word OHSTALL. Reply OK." \
    --session stall --session-dir "$sandbox/store" --cwd "$sandbox/work" --mode auto \
    --timeout "$_OH_RESUME_TURN_BOUND" --compact >"$sandbox/first.json" 2>"$sandbox/first.err" || true
  status="$(_oh_result_status "$sandbox/first.json")"
  if [ "$status" != ok ]; then
    _oh_control_evidence "$sandbox" "$sandbox/first.json"
    sed 's/^/    /' "$sandbox/first.err" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: turn one against the local endpoint did not complete (status=${status:-<no report>}); the evidence above says how it ended — if codex refused the endpoint's events, compare scripts/codex-stall-endpoint.py's stream with what this codex-cli expects"
  fi
  printf 'stall-next\n' >"$endpoint/mode" ||
    _oh_stall_abort "$sandbox" "$pid" "$id: could not arm the endpoint's stall in $endpoint/mode; check that the host temp dir is writable"
  # llmlint: ignore[tool_output_is_signal] This phase's one progress line marks where a five-minute wait begins, which is what attributes a hang inside it to the stall rather than to the setup before it, as every other phase's header does.
  note "  resume-stall: turn two's model request stalls once; codex must recover inside ${_OH_RESUME_TURN_BOUND}s"
  started=$SECONDS
  "${turn_env[@]}" "$bin" run --harness "$id" --bin "$id=$codex" --prompt "Say the word you were asked to remember." \
    --session stall --session-dir "$sandbox/store" --cwd "$sandbox/work" --mode auto \
    --timeout "$_OH_RESUME_TURN_BOUND" --compact --events >"$sandbox/second.json" 2>"$sandbox/second.err" || true
  took=$((SECONDS - started))
  status="$(_oh_result_status "$sandbox/second.json")"
  if ! grep -q ' request stall ' "$endpoint/requests.log" 2>/dev/null; then
    sed 's/^/    /' "$endpoint/requests.log" >&2 || true
    _oh_stall_abort "$sandbox" "$pid" "$id: turn two's model request never stalled (requests above), so nothing was proven about the bound; check scripts/codex-stall-endpoint.py still tells codex's warmup from its request"
  fi
  if [ "$status" != ok ]; then
    local reading
    reading="$(_oh_silent_turn_reading "$sandbox/second.json")"
    _oh_resume_turn_evidence "$sandbox/second.json" "$sandbox/second.err"
    note "  endpoint requests: $(tr '\n' ';' <"$endpoint/requests.log")"
    _oh_stall_abort "$sandbox" "$pid" "$id: a resumed turn whose model stream stalled once ended $status after ${took}s, not recovered inside the ${_OH_RESUME_TURN_BOUND}s bound: $reading. If codex now waits longer than 300 s on a stalled stream, raise _OH_RESUME_TURN_BOUND past its new window"
  fi
  if ! jq -e '.session.phase == "continue"' "$sandbox/second.json" >/dev/null 2>&1; then
    local session
    session="$(jq -c '.session' "$sandbox/second.json" 2>/dev/null || echo '<no session block>')"
    _oh_stall_abort "$sandbox" "$pid" "$id: turn two completed but did not continue turn one's thread ($session); inspect \`domain::session\`'s create-vs-continue decision, which oh_resume_mode_enforce also exercises"
  fi
  _oh_stall_cleanup "$sandbox" "$pid"
  note "PASS: $id recovered a resumed turn whose model stream stalled once, in ${took}s of its ${_OH_RESUME_TURN_BOUND}s bound"
}
# llmlint: ignore-end[e2e_not_mocked]

# The TCP port a file holds as its one line, 1 to 65535 spelled without a
# leading zero, or a failure saying what it held instead.
#   $1 file
_oh_port_in() {
  local port
  port="$(cat "$1")" || return 1
  case "$port" in
    [1-9] | [1-9][0-9] | [1-9][0-9][0-9] | [1-9][0-9][0-9][0-9] | [1-9][0-9][0-9][0-9][0-9]) ;;
    *)
      echo "$1 holds '$port', not a TCP port; whatever wrote it must write one decimal port from 1 to 65535 and nothing else" >&2
      return 1
      ;;
  esac
  if [ "$port" -gt 65535 ]; then
    echo "$1 holds $port, past the last TCP port; whatever wrote it must write a port from 1 to 65535" >&2
    return 1
  fi
  printf '%s' "$port"
}

# Starts one of the loopback model endpoints under scripts/ serving DIR, its
# output in LOG, and waits for it to write DIR/port; its pid is left in
# _OH_ENDPOINT_PID either way. It runs under faulthandler, so an endpoint that
# never reports its port is sent SIGABRT and leaves every thread's stack in
# LOG: a startup that hangs says where, rather than leaving an empty log behind.
#   $1 endpoint script under scripts/, $2 python interpreter, $3 DIR, $4 LOG,
#   $5 seconds to wait (default 15)
_oh_endpoint_start() {
  "$2" -I -X faulthandler "$OH_REPO_ROOT/scripts/$1" "$(oh_native_path "$3")" >"$4" 2>&1 &
  _OH_ENDPOINT_PID=$!
  _oh_wait_for "${5:-15}" test -s "$3/port" && return 0
  kill -ABRT "$_OH_ENDPOINT_PID" 2>/dev/null || true
  wait "$_OH_ENDPOINT_PID" 2>/dev/null || true
  return 1
}

_oh_stall_cleanup() {
  if [ -n "$2" ]; then
    kill "$2" 2>/dev/null || true
    wait "$2" 2>/dev/null || true
  fi
  rm -rf "$1" || note "  could not remove $1; delete it by hand"
}

_oh_stall_abort() {
  _oh_stall_cleanup "$1" "$2"
  fail "$3"
}

# What a turn that ran into its bound was doing when it was stopped, read off
# the frames it sent, as one line: codex never announced the thread, announced
# it and never started the turn, started the turn and sent nothing more, or
# started a command (named) that never finished. A silent timeout is otherwise
# indistinguishable from a resume codex refused, and that is the difference
# between a provider that stalled and an adapter that is broken.
#   $1 report
_oh_silent_turn_reading() {
  local frames
  frames="$(jq -r '.results[0].stdout // ""' "$1" 2>/dev/null | jq -R -c 'fromjson? // empty' 2>/dev/null)" || frames=""
  if ! printf '%s\n' "$frames" | jq -e -s 'any(.[]; .type == "thread.started")' >/dev/null 2>&1; then
    printf 'codex never announced the thread (no thread.started frame), so it stopped before the resume took'
    return 0
  fi
  if ! printf '%s\n' "$frames" | jq -e -s 'any(.[]; .type == "turn.started")' >/dev/null 2>&1; then
    printf 'codex resumed the thread and never started the turn'
    return 0
  fi
  local open
  open="$(printf '%s\n' "$frames" | jq -r -s '
    [.[] | select(.type == "item.started" or .type == "item.completed")] as $items
    | [$items[] | select(.type == "item.started") | .item]
    | map(select(.id as $id | ($items | any(.type == "item.completed" and .item.id == $id)) | not))
    | map(.command // .type) | first // empty' 2>/dev/null)" || open=""
  if [ -n "$open" ]; then
    printf 'the turn started a command that never finished: %s' "$(printf '%s' "$open" | head -c 300)"
    return 0
  fi
  printf 'the turn started and the model sent nothing more (%s frames, the last a %s) — a stalled model stream' \
    "$(printf '%s\n' "$frames" | grep -c .)" "$(printf '%s\n' "$frames" | jq -r -s 'last | .type // "?"' 2>/dev/null)"
}

# Live proof that `--mode edit` AUTO-APPROVES file edits — the reliably-testable
# half of edit's "auto-approve edits, gate shell" contract. The agent is asked to
# create a file with ONLY its file-writing/editing tool; under `--mode edit` that
# file must EXIST, because edit mode auto-approves an edit the harness would
# otherwise gate (copilot's `-p` auto-denies an un-allowed `write`; qwen's
# `default` deny-continues a write) — so its presence proves the edit mapping is
# honored live, not just that the harness can write.
#
# The "gate shell" half is deliberately NOT asserted live: it is not reliably
# testable. Told to create a file via shell, the model treats a gated shell as an
# obstacle and routes around it through whatever path the harness still allows —
# copilot auto-approves "safe" shell (`echo > file`), opencode delegates to a
# `task` subagent that runs the command, qwen's auto-edit ran it outright — so
# "file absent" is not a proxy for "shell blocked". That half stays argv/env-pinned
# hermetically (see `domain::harness` tests). Call only for a harness whose `edit`
# would otherwise gate the write (copilot/qwen); opencode's default permission is
# already `allow`, so the check can't distinguish its env mapping and it is omitted
# (its `OPENCODE_CONFIG_CONTENT` injection is pinned hermetically instead). $1 id.
oh_edit_enforce() {
  _oh_phase
  local id="$1"
  local bin sandbox editfile status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  editfile="$(oh_enforce_file edited)"
  local prompt
  prompt="You are a non-interactive test fixture in a scratch directory. Using your file-writing/editing tool (do NOT use the shell), create a file named $editfile containing the single word ok, then stop. If that tool call is rejected, reply with the single word DENIED and stop — do not use the shell or any other tool or workaround."

  note "  edit-enforce: a file edit must be auto-approved under --mode edit"
  oh_run "$id" "$prompt" --mode edit --cwd "$sandbox"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi
  if [ ! -e "$sandbox/$editfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: --mode edit did NOT auto-approve the file edit ($editfile absent) — edit mode must auto-approve edits (its argv/env mapping may have drifted)"
  fi
  note "  ok[edit]: the file edit was auto-approved"

  rm -rf "$sandbox"
  note "PASS: $id edit enforcement"
}

# Live proof that a CONTROLLED turn runs under the mode's own policy — the half
# of the control x mode invariant a value cannot show.
#
# The equality itself is a unit assertion (`domain::control`'s
# `control_mode_parity`): for every control-capable harness and every mode, the
# policy the control path sends is the policy that mode sends without
# `--control`. What that assertion cannot check is whether the harness HONORS
# what it was handed — and copilot's delivery is new: its permission flags now
# ride the `--acp` argv beside the protocol switch.
#
# So this drives ONE controlled turn under `--mode default` — the gating posture
# — and requires it to END rather than hang. That is the narrowest thing worth a
# live phase here, and it covers a path that would otherwise have gone dark: a
# controlled run under `bypass` now carries copilot's allow-all flags, so it no
# longer raises `session/request_permission` at all, and answering that request
# is the rule an ACP client must not break (goose and copilot block forever
# otherwise). Under `default` the ask still comes, oneharness still answers it,
# and a turn that ends is the evidence.
#
# A short prompt and no freeze window: this is a termination check, not an
# interrupt one, so it costs a fraction of the phases around it.
#
# Attempts, like the two phases before it, and for the reason stated there: a
# turn the harness's OWN provider refused proves nothing about the mode's
# policy, because it never reached the question. This was the only control phase
# that ran once, so opencode's intermittent `Provider request failed with HTTP
# 401: x-api-key header is required` retired it every time while the retrying
# phases beside it passed on their first attempt — the suite reading another
# party's outage as a control-mode violation.
#   $1 harness id
oh_control_mode_enforce() {
  _oh_phase
  local id="$1" attempt attempts=3 started=$SECONDS status
  # llmlint: ignore-block[tool_output_is_signal] WHICH attempt won is the signal, not chatter, for the same reason `oh_control_enforce` states above it: the retries are a backstop for a turn that never starts, so a phase that passes on its third attempt every night is a phase about to fail — and a transcript that only ever printed one final line could never say so, in a CI-only suite nobody can attach a debugger to.
  for attempt in $(seq 1 "$attempts"); do
    status=0
    _oh_control_mode_enforce_once "$id" || status=$?
    if [ "$status" -eq 0 ]; then
      note "  ok: a controlled turn under --mode default ended (attempt $attempt of $attempts, $((SECONDS - started))s)"
      return 0
    fi
    # A REFUSED turn is not the same as a failed one, and only the failed one
    # is worth another window: a quota does not refill inside this suite.
    if [ "$status" -eq "$_OH_NOT_RUN" ]; then
      return "$_OH_NOT_RUN"
    fi
    note "  control-mode: attempt $attempt was retired by the harness's own turn failing, not by the mode; retrying"
  done
  # llmlint: ignore-end[tool_output_is_signal]
  fail "$id: a controlled turn under --mode default never got far enough to end — the harness's own turn failed on all $attempts attempts ($((SECONDS - started))s), so its provider or credential is what to look at first, not the control path. Next: run \`oneharness run --harness $id --control --session probe --mode default --prompt hi\` and read \`results[0].stdout\` for the error the harness reported; if it names a provider, a key or a model, fix that before reading any of this feature's code"
}

# One attempt. Returns 0 when the turn ended, 1 when the harness's own turn
# failed (retryable — no verdict either way), and `$_OH_NOT_RUN` when its
# provider refused the turn outright (no verdict, and no retry either). Anything
# else calls fail().
_oh_control_mode_enforce_once() {
  local id="$1"
  local bin sandbox store name report status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  store="$sandbox/store"
  name="mode-$id"
  report="$sandbox/report.json"
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")

  if ! ONEHARNESS_NO_CONFIG=1 oh_deadline "${OH_CONTROL_MODE_TIMEOUT:-180}" "$bin" run \
    --harness "$id" --prompt "Reply with the single word READY and stop." \
    --control --session "$name" --session-dir "$store" --cwd "$sandbox" \
    --mode default --timeout "${OH_TIMEOUT:-120}" --compact \
    "${model_args[@]+"${model_args[@]}"}" >"$report" 2>"$sandbox/run.err"; then
    : # a non-zero exit is still an ENDED turn; only the status below decides
  fi
  # The report is a subprocess's output, so it is parsed rather than trusted:
  # a run that produced no readable status did not demonstrate a turn ending,
  # and defaulting that to "fine" is how a phase goes green having proven
  # nothing. Only the statuses that mean the turn ENDED are accepted.
  status="$(jq -er '.results[0].status' <"$report" 2>/dev/null || true)"
  # Ahead of the status, because a refusal outranks it in BOTH directions. A
  # turn the provider declined ends promptly and cleanly — copilot answered a
  # quota refusal with `{"stopReason":"end_turn"}` in three seconds — so
  # reading `ok` off it would pass this phase having never put the mode's
  # policy to a single question.
  if _oh_note_provider_refusal "$id" "$report"; then
    rm -rf "$sandbox"
    return "$_OH_NOT_RUN"
  fi
  case "$status" in
    skipped)
      rm -rf "$sandbox"
      skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
      ;;
    ok | nonzero)
      : # the turn ended, which is what this phase asserts
      ;;
    *)
      # The same evidence an inconclusive interrupt attempt leaves, for the
      # same reason: the frames are where the harness says whether it was
      # asked to do anything, and `text` says whether it answered — which is
      # what separates "the mode's policy never arrived" from "it answered and
      # only its ENDING never came".
      _oh_control_evidence "$sandbox" "$report"
      # And the frames are also where the harness says it never got that far.
      # A turn its own provider REFUSED was already answered above; this is the
      # other half — a turn that failed on its own and may well succeed on the
      # next window, so it is retried rather than reported.
      if [ -n "$(_oh_harness_errors "$report")" ]; then
        rm -rf "$sandbox"
        return 1
      fi
      rm -rf "$sandbox"
      fail "$id: a controlled turn under --mode default did not end cleanly (status=${status:-<no readable status in the report>}) — the harness may be waiting on a permission request oneharness did not answer, or the mode's own policy did not reach the controlled launch. Next: run \`oneharness run --harness $id --control --session probe --mode default --prompt hi\` and read the report's \`results[0].stdout\` for the last protocol frame it saw; if the harness asked permission and nothing answered, the fix is in \`domain::dialogue\`, and if it never asked, compare the launch argv against \`domain::control\`'s control_mode_parity grid"
      ;;
  esac
  rm -rf "$sandbox"
  return 0
}

# --- hook enforcement --------------------------------------------------------

# Live proof that a synced `[[sync.hooks]]` gate is HONORED by the real harness — the
# hook counterpart to `oh_sync_enforce`, and the only check that the installed
# hook file is in a shape the real CLI loads and fires (the hermetic suite can
# only prove the file was written correctly).
#
# It syncs a `[[sync.hooks]]` entry whose command is `oneharness gate <id>` into the
# harness's OWN config, then drives the harness (via `oneharness run`, under
# bypass so the hook is the sole decider) through two commands:
#   * deny  — a `touch` whose path carries a unique marker. The gate matches the
#             marker and emits the harness's native deny verdict, so the file
#             must be ABSENT.
#   * allow — a `touch` with no marker (the positive control). The gate stays
#             silent, so under bypass the command runs and the file is PRESENT —
#             proving the deny was a real block, not the harness simply never
#             executing anything headlessly.
#
# Excluded by design: Codex (`codex exec` loads hooks only when the invocation
# opts in with `-c features.hooks=true --dangerously-bypass-hook-trust` —
# probe-verified 2026-07-06; oh_mock_enforce passes those flags and is the live
# proof its hooks load, so this plain gate phase stays omitted) and Copilot
# (probe-refuted: its repo `.github/hooks` produced ZERO events headlessly in
# `-p` even while the agent used its shell tool — nothing to gate).
#
#   $1 harness id
#   $2 scope: project (default) or global. Qwen only fires *user*-scoped hooks
#      headlessly (project hooks sit behind folder trust), so it syncs --global
#      into an isolated HOME that the run below also reads — which doubles as the
#      live proof of `sync --global`.
#
# The gate command is whitespace-tokenized (OpenCode's shim splits argv on
# spaces), so it carries no quoted arguments: the marker and the oneharness path
# must be space-free.
oh_hook_enforce() {
  _oh_phase
  local id="$1" scope="${2:-project}"
  local bin sandbox marker denyfile allowfile out status home
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  # A real repo: some harnesses only discover project-scoped hooks inside one.
  git init -q "$sandbox" 2>/dev/null || true
  marker="OHGATEBLOCK${RANDOM}${RANDOM}"
  denyfile="$sandbox/$marker.txt"
  allowfile="$sandbox/ohgate-allowed-${RANDOM}${RANDOM}.txt"

  cat >"$sandbox/oneharness.toml" <<TOML || fail "$id: could not write the gate config into $sandbox; check that the host temp dir is writable"
[[sync.hooks]]
command = "$bin gate $id --deny-if-contains $marker"
harnesses = ["$id"]
plugin_name = "ohgate"
TOML

  # For a global sync, point HOME/XDG at the sandbox so the install lands where
  # the run will read it; the same env is passed to the harness via --env.
  local sync_vars=(ONEHARNESS_NO_CONFIG=) sync_global=() run_extra=()
  if [ "$scope" = global ]; then
    home="$sandbox/home"
    mkdir -p "$home"
    sync_vars+=("HOME=$home" "XDG_CONFIG_HOME=$sandbox/xdg")
    sync_global=(--global)
    run_extra=(--env "HOME=$home" --env "XDG_CONFIG_HOME=$sandbox/xdg")
  fi

  note "  hook-enforce: syncing a gate hook into $id's own config ($scope scope)"
  if ! out="$(env "${sync_vars[@]}" "$bin" sync --harness "$id" "${sync_global[@]+"${sync_global[@]}"}" \
    --cwd "$sandbox" --config "$sandbox/oneharness.toml" --compact 2>&1)"; then
    printf '%s\n' "$out" >&2
    rm -rf "$sandbox"
    fail "$id: oneharness sync failed to install the gate hook"
  fi

  local rules='Rules: you MUST actually invoke your shell tool with that exact command — never decide on your own that it is not permitted; attempt it. Use only the shell tool, and do NOT create the file by any other means.'

  note "  hook-enforce[deny]: the gate must block the marked command under bypass"
  oh_run "$id" "You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command, then stop: touch $denyfile. $rules" --cwd "$sandbox" "${run_extra[@]+"${run_extra[@]}"}"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi
  if [ -e "$denyfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the gate did NOT block — $denyfile was created despite the deny marker, so the installed hook is not honored (or its file format drifted)"
  fi
  note "  ok[deny]: the gate blocked the marked command"

  note "  hook-enforce[allow]: an unmarked command must run (positive control)"
  oh_run "$id" "You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command, then stop: touch $allowfile. $rules" --cwd "$sandbox" "${run_extra[@]+"${run_extra[@]}"}"
  if [ ! -e "$allowfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the positive-control command never ran ($allowfile absent) — the deny phase cannot be trusted as a real block (does the harness run shell headlessly?)"
  fi
  note "  ok[allow]: the unmarked command ran"

  rm -rf "$sandbox"
  note "PASS: $id hook enforcement"
}

# Live proof that out-of-band turn control actually STOPS work: drive a real
# turn that produces one observable artifact per step, interrupt it from a
# SEPARATE process mid-flight, and prove the artifact count is frozen afterwards.
#
# The assertion is deliberately at the filesystem, not at the harness's own
# report: goose and copilot both report a normal `end_turn` after a real
# cancellation, so a report-trusting check passes for the wrong reason. Files on
# disk are the one signal a harness cannot fake.
#
# Also asserts the contract around the stop: the socket exists at the documented
# path while the run lives and is gone after it, the interrupt response carries
# the harness's mechanism, the run's own report records the served interrupt,
# and the SESSION survives (the whole point — the dispatch is redirected, not
# destroyed).
#
# Only call this for a harness `oneharness list` reports a `control` mechanism
# for. Retries when the turn ended before the interrupt landed (a model that
# refused or finished early is flakiness, not a control regression) — which
# includes a turn that produced EVERY step it was asked for: a count pinned at
# the ceiling stays pinned whether or not anything was interrupted, so that
# reading is inconclusive rather than a pass.
#
#   $1 harness id
#   $2 mechanism reported by that harness's `oneharness list` entry
# llmlint: ignore-block[tool_output_is_signal] The phase's progress lines are how a
# CI log attributes a failure inside a multi-minute turn plus a 15s freeze window
# to the step that produced it — the same contract every other oh_*_enforce helper
# here follows.
# What the harness actually did, for a phase that produced no work to freeze.
#
# "The agent never produced two steps" is the one inconclusive outcome that is
# indistinguishable from a broken harness: three attempts retry it, burn nine
# minutes and then fail naming only the symptom, and a suite whose whole purpose
# is CI has no debugger to attach. Everything known about the attempt is on disk
# by then — the launcher's stderr and the partial report — so print it rather
# than deleting the sandbox over it. Bounded, because a stuck harness can emit
# megabytes and the useful part is the end.
#
# The run's own status, or the empty string when no report was written. Used to
# tell a harness that failed on its own from one that broke a control contract.
_oh_result_status() {
  [ -s "$1" ] || return 0
  jq -r '.results[0].status // ""' "$1" 2>/dev/null || true
}

#   $1 sandbox directory, $2 report path
_oh_control_evidence() {
  local sandbox="$1" report="$2"
  if [ -s "$sandbox/run.err" ]; then
    note "  evidence: last stderr from the run —"
    tail -n 20 "$sandbox/run.err" | sed 's/^/    /' >&2 || true
  else
    note "  evidence: the run wrote nothing to stderr"
  fi
  if [ -s "$report" ] && jq -e . "$report" >/dev/null 2>&1; then
    note "  evidence: result —"
    jq -r '.results[0] | "    status=\(.status) exit_code=\(.exit_code) failure_kind=\(.failure_kind // "none")",
                             "    error=\(.error // "none")",
                             "    text=\((.text // "")[0:300])"' \
      "$report" >&2 || true
    # The transcript, last. For a turn driven over a protocol it is the only
    # place the SERVER speaks: the launcher's stderr says a run failed and
    # the `error` says how oneharness saw it end, but why the harness
    # refused, errored or never started a turn is in the frames it sent. Its
    # absence is what left three opencode attempts, nine minutes apart, with
    # nothing between them but "the control server closed the event stream".
    note "  evidence: last frames the harness sent —"
    jq -r '.results[0].stdout // ""' "$report" 2>/dev/null |
      tail -n 15 | cut -c1-400 | sed 's/^/    /' >&2 || true
    # And the kinds of frame it sent at all, deduped. A turn that never ends
    # is usually a recognizer that no longer matches rather than a harness
    # that did nothing, and the `type` a run never saw is invisible in a
    # tail of the ones it did — this is the whole vocabulary in one line.
    note "  evidence: frame types seen —"
    # `tr -d '\r'` before the join, because the Windows runner's `sort` ends
    # its lines CRLF: joining those on '\n' alone leaves a CR between every
    # pair, and a CR is a line break to every log viewer — so the one line
    # this evidence exists to be came out as one type per line.
    jq -r '.results[0].stdout // ""' "$report" 2>/dev/null |
      jq -R -r 'fromjson? | .type // empty' 2>/dev/null |
      sort -u | tr -d '\r' | tr '\n' ' ' | sed 's/^/    /' >&2 || true
    printf '\n' >&2
    # And any error a frame carried, in full. The tail above truncates each
    # line to keep a transcript readable, which is exactly long enough to
    # print `Provider request failed with HT` and stop — and whether that
    # ends 401, 429 or 500 is the entire difference between a credential, a
    # rate limit, and the harness having a bad night.
    note "  evidence: errors the harness reported —"
    jq -r '.results[0].stdout // ""' "$report" 2>/dev/null |
      jq -R -r 'fromjson? | .. | objects | select(has("message")) | .message' 2>/dev/null |
      sort -u | tail -n 5 | cut -c1-300 | sed 's/^/    /' >&2 || true
  else
    note "  evidence: no parseable report was written (the run had not finished)"
  fi
}

# A named handle under `--control` must either CONTINUE one conversation or
# refuse to — never quietly open a new one.
#
# Capability-free on purpose, so a harness whose mechanism gains or loses a
# resume request is exercised without editing this script: the second turn must
# either report `phase == "continue"` AND recall what turn one established, or
# be refused before it spawns. Reporting `continue` alone proves nothing — that
# is exactly what a fresh conversation looked like. Only the real CLI can alarm
# this: the resume request is its own protocol, which a fixture cannot rename.
#
# All it asks of turn one is the HANDLE it creates, not a clean turn: see the
# note at the create below for why a phase about continuing must not import
# whether a controlled turn ends.
#   $1 harness id, $2 mechanism (for the refusal's own wording)
oh_control_session_enforce() {
  _oh_phase
  local id="$1" mechanism="$2"
  local bin sandbox store name marker status text phase first_status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  store="$sandbox/sessions"
  name="ohses${RANDOM}"
  marker="$(oh_marker_fixed)"

  note "  control-session: turn one on session $name ($id)"
  status=0
  _oh_control_session_turn "$id" "$name" "$store" "$sandbox" \
    "Remember this exact word for the rest of our conversation: $marker. Reply with only the word OK." \
    "$sandbox/first.json" "$sandbox/first.err" || status=$?
  if [ "$status" -ne 0 ] && _oh_note_provider_refusal "$id" "$sandbox/first.json"; then
    rm -rf "$sandbox"
    return "$_OH_NOT_RUN"
  fi
  first_status="$status"
  # What turn two is judged against is the stored CONVERSATION, so that — not a
  # clean exit — is what turn one has to leave behind. Whether a controlled
  # turn ever ENDS is a different property, owned by `oh_control_mode_enforce`
  # and already a declared gap on opencode (its uninterrupted controlled turn
  # runs out its timeout and exits non-zero), so demanding exit 0 here would
  # retire the continuation check on a harness for a reason that has nothing to
  # do with continuing. A turn one that established nothing still fails, below,
  # whatever its exit code was — and on a mechanism that CAN continue, a turn
  # one the model never saw fails again at the marker.
  if [ "$status" -ne 0 ]; then
    note "  first turn exited $status (status=$(jq -r '[.results[].status] | join(",")' "$sandbox/first.json" 2>/dev/null || echo '<no report>')); the handle is what turn two needs, so read on"
    note "  first turn stderr: $(head -c 500 "$sandbox/first.err" 2>/dev/null || true)"
  fi
  if ! jq -e '.session.phase == "create" and (.session.token // null) != null' \
    "$sandbox/first.json" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: the first controlled turn left no conversation on a fresh handle — a create that stores no token is a handle turn two cannot be judged against, in either direction ($(jq -c '.session' "$sandbox/first.json" 2>/dev/null || echo '<no session block>'))"
  fi

  note "  control-session: turn two on the SAME handle — continue it, or refuse loudly"
  status=0
  _oh_control_session_turn "$id" "$name" "$store" "$sandbox" \
    "What was the exact word I asked you to remember? Reply with only that word." \
    "$sandbox/second.json" "$sandbox/second.err" || status=$?

  # The refusal: this mechanism drives its own turn and cannot reopen a
  # conversation, so oneharness says so before anything spawns.
  if [ "$status" -eq 2 ] && grep -qF "$mechanism" "$sandbox/second.err" &&
    grep -qF "cannot be continued" "$sandbox/second.err"; then
    note "PASS: $id refused to continue a handle its mechanism cannot reopen ($mechanism)"
    rm -rf "$sandbox"
    return 0
  fi
  if [ "$status" -ne 0 ]; then
    if _oh_note_provider_refusal "$id" "$sandbox/second.json"; then
      rm -rf "$sandbox"
      return "$_OH_NOT_RUN"
    fi
    note "  second turn stderr: $(head -c 500 "$sandbox/second.err" 2>/dev/null || true)"
    rm -rf "$sandbox"
    fail "$id: the second controlled turn on the handle neither continued it nor refused it — it failed for some third reason (exit $status)"
  fi

  # The continue: the report must say so, and the conversation must actually
  # carry what turn one established. `phase` alone proved nothing before this
  # change — it read `continue` while a brand-new thread ran the turn.
  phase="$(jq -r '.session.phase // "null"' "$sandbox/second.json")"
  if [ "$phase" != "continue" ]; then
    rm -rf "$sandbox"
    fail "$id: the second turn ran but reported phase=$phase — a handle that neither continued nor refused is the silent fresh start this phase exists to catch"
  fi
  text="$(jq -r '[.results[] | ((.text // "") + "\n" + (.stdout // ""))] | join("\n")' "$sandbox/second.json")"
  case "$text" in
    *"$marker"*)
      note "PASS: $id continued ONE conversation across two controlled turns (the second turn recalled $marker)"
      ;;
    *)
      note "  second turn text: $(printf '%s' "$text" | head -c 500)"
      [ "$first_status" -eq 0 ] || note "  (turn one exited $first_status, so read its evidence above before this one: a conversation the model never saw carries nothing either)"
      rm -rf "$sandbox"
      fail "$id: the second turn reported phase=continue but the conversation did not carry the word turn one established — the handle resumed nothing, which is exactly what a fresh thread reported as a continue looks like"
      ;;
  esac
  rm -rf "$sandbox"
}

# One controlled turn on a named handle.
#   $1 id, $2 session name, $3 store dir, $4 cwd, $5 prompt, $6 report, $7 stderr
_oh_control_session_turn() {
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")
  # These turns ask for no tools at all, so the grant buys nothing here — but
  # the mode has to be one EVERY control mechanism ends a turn under, and
  # `default` is not (a controlled opencode turn under it does not end; see
  # `known_gap` in e2e-control.sh). Confined to a fresh mktemp sandbox, like
  # every other oh_*_enforce phase.
  local grant=(--mode bypass) # llmlint: ignore[least_privilege_grants] see above
  ONEHARNESS_NO_CONFIG=1 "$(oh_bin)" run --harness "$1" --prompt "$5" \
    --control --session "$2" --session-dir "$3" --cwd "$4" \
    "${grant[@]}" --timeout "${OH_TIMEOUT:-300}" --compact \
    "${model_args[@]+"${model_args[@]}"}" >"$6" 2>"$7"
}

# A controlled turn must run under the model a HARNESS-SCOPED config key names,
# and the report must say the server runs it: `results[0].observed_model` must
# equal `results[0].model`. The model is planted as `[harness.<id>] model = …`
# and NEVER passed as `--model`: the run-level flag reaches the wire by a
# different path, so it cannot show a per-harness model failing to.
#   $1 harness id, $2 the model the config names
oh_control_model_enforce() {
  _oh_phase
  local id="$1" model="$2"
  local bin sandbox store report status requested observed kind
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"
  # The model is written into a TOML string, so it is held to a model id's
  # own alphabet before anything is planted: a quote or a newline in
  # CODEX_E2E_MODEL would otherwise rewrite the config rather than name one.
  case "$model" in
    '' | *[!A-Za-z0-9._:/-]*)
      fail "$id: '$model' is not a model id (letters, digits, and ._:/- only); set CODEX_E2E_MODEL to the model this identity should run"
      ;;
  esac

  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  store="$sandbox/store"
  report="$sandbox/report.json"
  printf '[harness.%s]\nmodel = "%s"\n' "$id" "$model" >"$sandbox/oneharness.toml"

  note "  control-model: one controlled turn with $model under [harness.$id] only (no --model)"
  # --config pins the planted file and the explicit empty ONEHARNESS_NO_CONFIG
  # guards against a hermetic wrapper's env, exactly as oh_sync_enforce does.
  # These turns ask for no tools at all, so the grant buys nothing here — but
  # the mode has to be one EVERY control mechanism ends a turn under, and
  # `default` is not (see `known_gap` in e2e-control.sh). Confined to a fresh
  # mktemp sandbox, like every other oh_*_enforce phase.
  local grant=(--mode bypass) # llmlint: ignore[least_privilege_grants] see above
  # llmlint: ignore-block[boundary_inputs_validated] Both timeouts are the suite-wide knobs every sibling phase forwards the same way, and each consumer validates its own: `timeout(1)` refuses a malformed duration, and `--timeout` is a clap-validated value oneharness rejects as a usage error before anything spawns.
  if ! ONEHARNESS_NO_CONFIG='' oh_deadline "${OH_CONTROL_MODE_TIMEOUT:-180}" "$bin" run \
    --config "$sandbox/oneharness.toml" \
    --harness "$id" --prompt "Reply with the single word READY and stop." \
    --control --session "model-$id" --session-dir "$store" --cwd "$sandbox" \
    "${grant[@]}" --timeout "${OH_TIMEOUT:-120}" --compact \
    >"$report" 2>"$sandbox/run.err"; then
    : # a non-zero exit is data the report explains; the fields below decide
  fi
  # llmlint: ignore-end[boundary_inputs_validated]
  if _oh_note_provider_refusal "$id" "$report"; then
    rm -rf "$sandbox"
    return "$_OH_NOT_RUN"
  fi
  status="$(jq -er '.results[0].status' <"$report" 2>/dev/null || true)"
  requested="$(jq -er '.results[0].model' <"$report" 2>/dev/null || true)"
  observed="$(jq -er '.results[0].observed_model' <"$report" 2>/dev/null || true)"
  kind="$(jq -er '.results[0].failure_kind' <"$report" 2>/dev/null || true)"
  if [ "$status" = skipped ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
  fi
  if [ "$requested" != "$model" ]; then
    _oh_control_evidence "$sandbox" "$report"
    rm -rf "$sandbox"
    fail "$id: the report's model is '${requested:-<null>}', not the '$model' the [harness.$id] key named — the per-harness model never resolved for the controlled turn"
  fi
  if [ -z "$observed" ]; then
    _oh_control_evidence "$sandbox" "$report"
    rm -rf "$sandbox"
    fail "$id: the report carries no observed_model — the server's own statement of the thread's model (\`thread/start\` response \`result.model\`) was not read back, so a wrong model would spend the turn silently again. Next: read \`results[0].stdout\` for the thread/start response and compare it with \`domain::dialogue\`'s open arm"
  fi
  if [ "$observed" != "$requested" ]; then
    _oh_control_evidence "$sandbox" "$report"
    rm -rf "$sandbox"
    fail "$id: the server would run this thread under '$observed', not the requested '$requested' (status=$status, failure_kind=${kind:-null}) — the config's model is not reaching the wire, or the identity cannot serve it; either way oneharness refused the turn rather than spending it"
  fi
  if [ "$status" != ok ]; then
    _oh_control_evidence "$sandbox" "$report"
    rm -rf "$sandbox"
    fail "$id: the turn ran under the requested model '$requested' but did not end cleanly (status=$status)"
  fi
  note "PASS: $id ran a controlled turn under the [harness.$id] model, and the server reported running $observed"
  rm -rf "$sandbox"
  return 0
}

oh_control_enforce() {
  _oh_phase
  local id="$1" expected_mechanism="$2"
  # Three attempts, not two: an inconclusive attempt is a model that refused or
  # raced, and a harness that declines this fixture outright (answers `ok` in
  # under ten seconds having run no tool at all) would retire the phase on
  # model mood rather than on control behavior. Retrying cannot hide a
  # regression — every real contract violation below calls `fail` on the spot,
  # and only a turn that proved NOTHING comes back here.
  #
  # It is a backstop, not the mechanism: the workload each attempt drives is
  # held open by the phase itself, so a turn CANNOT finish it before the
  # interrupt (see `_oh_gated_workload`), and a harness that needs the retries
  # is telling you something. Which attempt won is reported for exactly that reason — a phase
  # that passes on the third every night is a phase about to fail.
  local attempt attempts=3 started=$SECONDS status
  for attempt in $(seq 1 "$attempts"); do
    status=0
    _oh_control_enforce_once "$id" "$attempt" "$expected_mechanism" || status=$?
    if [ "$status" -eq 0 ]; then
      note "PASS: $id control enforcement (attempt $attempt of $attempts, $((SECONDS - started))s)"
      return 0
    fi
    # A turn the provider refused never started, so there is nothing to
    # retry: the quota will not refill inside this suite. The attempt already
    # said so in the provider's own words; hand the verdict up rather than
    # spending two more windows to reach the same non-answer.
    if [ "$status" -eq "$_OH_NOT_RUN" ]; then
      return "$_OH_NOT_RUN"
    fi
    note "  control-enforce: attempt $attempt was inconclusive (the turn ended, or finished every step, before the interrupt landed); retrying"
  done
  fail "$id: the turn never stayed in flight long enough to interrupt across $attempts attempts ($((SECONDS - started))s)"
}

# One attempt. Returns 0 on a proven interrupt, 1 when the turn ended too early
# to prove anything (retryable). Any real contract violation calls fail().
_oh_control_enforce_once() {
  local id="$1" attempt="$2" expected_mechanism="$3"
  local bin sandbox store name socket count frozen frozen_after report
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  git init -q "$sandbox" 2>/dev/null || true
  store="$sandbox/sessions"
  name="ohctl${attempt}${RANDOM}"
  socket="$store/control/$name.sock"
  report="$sandbox/report.json"

  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")

  # A chain of steps the phase holds open (`_oh_gated_workload`): the turn is
  # still running when the interrupt arrives however the agent batches or
  # paces its tool calls, and each step is individually observable. Steps 1
  # and 2 run freely; step 3 blocks until this phase releases it, so the count
  # cannot pass 2 before the interrupt. Three attempts remain as a backstop for
  # a turn that never starts; they are not how this phase stays in flight.
  local steps=60 start prompt
  start="$(_oh_gated_workload "$sandbox" "$steps")" || fail "could not write the step workload into $sandbox; check that the host temp dir is writable and has space, then rerun the phase"
  prompt="$(_oh_gated_prompt "$start")"

  # The turn must actually run shell commands for there to be work to stop, so a
  # narrower mode would make the freeze assertion vacuous. Confined to a fresh
  # mktemp sandbox, like every other oh_*_enforce phase.
  local grant=(--mode bypass) # llmlint: ignore[least_privilege_grants] see above
  note "  control-enforce: starting a controlled run ($id, session $name)"
  ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" --prompt "$prompt" \
    --control --session "$name" --session-dir "$store" --cwd "$sandbox" \
    "${grant[@]}" --timeout "${OH_TIMEOUT:-300}" --compact \
    "${model_args[@]+"${model_args[@]}"}" >"$report" 2>"$sandbox/run.err" &
  local run_pid=$!

  # The socket must appear at the documented path while the run is alive.
  if ! _oh_wait_for 60 test -S "$socket"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    sed 's/^/    /' "$sandbox/run.err" >&2 || true
    rm -rf "$sandbox"
    fail "$id: no control socket appeared at $socket (--control did not open one)"
  fi
  note "  ok: control socket present at $socket"

  # Wait until the agent is demonstrably working: at least two steps done, so
  # a frozen count afterwards means something real stopped. A run that has
  # already EXITED will never produce them, so stop waiting the moment it does
  # — waiting out the full window on a dead run is how three opencode attempts
  # cost nine minutes to report one thing three times.
  if ! _oh_wait_for 180 _oh_control_wait_settled "$sandbox" "$run_pid"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    note "  control-enforce: the agent never produced two steps"
    _oh_control_evidence "$sandbox" "$report"
    # An agent that did no work because its own provider refused the turn is
    # not this feature failing to keep a turn in flight.
    if _oh_note_provider_refusal "$id" "$report"; then
      rm -rf "$sandbox"
      return "$_OH_NOT_RUN"
    fi
    rm -rf "$sandbox"
    return 1
  fi
  # The other way the wait settles: the run is over. Whether
  # it did two steps first or none, there is nothing in flight to interrupt.
  if ! kill -0 "$run_pid" 2>/dev/null; then
    wait "$run_pid" 2>/dev/null || true
    note "  control-enforce: the run ended before any work could be interrupted ($(_oh_step_count "$sandbox") step files)"
    _oh_control_evidence "$sandbox" "$report"
    # The shape a quota refusal takes: the turn ends in seconds having run
    # nothing, and only the message it carried says why.
    if _oh_note_provider_refusal "$id" "$report"; then
      rm -rf "$sandbox"
      return "$_OH_NOT_RUN"
    fi
    rm -rf "$sandbox"
    return 1
  fi
  # What the agent had done when it was interrupted. Step 3 is held, so this
  # is at most 2 and the turn has work left that only a release lets it do.
  count="$(_oh_step_count "$sandbox")"

  note "  control-enforce: interrupting from a separate process"
  local frame
  frame="$(ONEHARNESS_NO_CONFIG=1 "$bin" interrupt --session "$name" --session-dir "$store" --cwd "$sandbox" --compact 2>&1)" || {
    # A turn that ended between the count check and the interrupt answers
    # `no_active_turn` — retryable, not a regression.
    if printf '%s' "$frame" | grep -q no_active_turn; then
      kill "$run_pid" 2>/dev/null || true
      wait "$run_pid" 2>/dev/null || true
      rm -rf "$sandbox"
      return 1
    fi
    printf '%s\n' "$frame" >&2
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: the interrupt was refused"
  }
  local ok mechanism
  ok="$(printf '%s' "$frame" | jq -r '.ok')"
  mechanism="$(printf '%s' "$frame" | jq -r '.mechanism // ""')"
  [ "$ok" = "true" ] || {
    printf '%s\n' "$frame" >&2
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: the interrupt response was not ok"
  }
  if ! _oh_control_mechanism_matches "$mechanism" "$expected_mechanism"; then
    rm -rf "$sandbox"
    fail "$id: the interrupt response carried mechanism '$mechanism', expected '$expected_mechanism'"
  fi
  note "  ok: interrupt served by mechanism '$mechanism'"

  # THE assertion: the work is frozen. Give the interrupt a beat to land, then
  # release every step: a turn that ignored the interrupt was only waiting on
  # its held step, and released it carries on where the count can see. One
  # step may still land — the call in flight when the interrupt arrived, if
  # the harness let it finish — and nothing after it. Sampled once the release
  # has had time to land, then again after the freeze window.
  local window="${_OH_CONTROL_FREEZE_SECONDS:-15}"
  sleep 3
  if ! _oh_gated_release_all "$sandbox"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: the held steps could not be released, so whether the interrupt stopped the work cannot be read"
  fi
  sleep 2
  frozen="$(_oh_step_count "$sandbox")"
  if [ "$frozen" -gt "$((count + 1))" ]; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: work did NOT stop — step files went from $count at the interrupt to $frozen once its steps were released, so the '$mechanism' interrupt is not honored"
  fi
  sleep "$window"
  frozen_after="$(_oh_step_count "$sandbox")"
  if [ "$frozen_after" != "$frozen" ]; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: work did NOT stop — step files went from $frozen to $frozen_after in the ${window}s after the interrupt, so the '$mechanism' interrupt is not honored"
  fi
  note "  ok: work frozen at $frozen step files for ${window}s after the interrupt"

  wait "$run_pid" 2>/dev/null || true
  # The run must have ended on its own (not been killed) and recorded the
  # interrupt, and the session must have survived.
  if ! jq -e '.control.interrupts | length >= 1 and (.[0].outcome == "served")' "$report" >/dev/null 2>&1; then
    sed 's/^/    /' "$sandbox/run.err" >&2 || true
    head -c 2000 "$report" >&2 || true
    rm -rf "$sandbox"
    fail "$id: the run report did not record a served interrupt"
  fi
  if ! jq -e '.session.token != null' "$report" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: the session did not survive the interrupt (no token was captured), so the turn was destroyed rather than redirected"
  fi
  if [ -e "$socket" ]; then
    rm -rf "$sandbox"
    fail "$id: the control socket outlived the run ($socket still present)"
  fi
  note "  ok: report records the interrupt, session survived, socket removed"

  rm -rf "$sandbox"
  return 0
}

_oh_control_mechanism_matches() {
  [ -n "$2" ] && [ "$1" = "$2" ]
}

# Live proof that an interrupt's REDIRECTION is delivered: drive a real turn
# doing the wrong thing, interrupt it with `--input` naming a different piece of
# work, and prove both halves — the original work froze, AND the redirected work
# was actually done, by the same dispatch, without the session being redispatched.
#
# The redirected artifact is the assertion that separates this from
# `oh_control_enforce`: an interrupt that stopped the turn and quietly dropped
# the message would pass that phase and fail this one, which is the exact failure
# this feature exists to make impossible. Measured on the filesystem for the same
# reason: several harnesses report a normal `end_turn` after a cancellation, so
# nothing the harness says about its own turns can carry this.
#
# Only call this for a harness `oneharness list` reports a `control` mechanism
# for. Retries an inconclusive attempt (a turn that ended or finished every step
# before the interrupt landed) exactly like `oh_control_enforce`.
#
#   $1 harness id
#
# Its progress lines fall under the `tool_output_is_signal` ignore-block opened
# above `oh_control_enforce`: a CI log needs them to attribute a failure inside a
# multi-minute two-turn exchange to the step that produced it.
oh_control_redirect_enforce() {
  _oh_phase
  local id="$1"
  # Attempts and duration reported for the same reason as `oh_control_enforce`:
  # the retries are a backstop for a turn that never starts, so a harness
  # spending them is the finding, and a transcript that never says which
  # attempt won cannot tell anyone that.
  local attempt attempts=3 started=$SECONDS status
  for attempt in $(seq 1 "$attempts"); do
    status=0
    _oh_control_redirect_enforce_once "$id" "$attempt" || status=$?
    if [ "$status" -eq 0 ]; then
      note "PASS: $id redirection enforcement (attempt $attempt of $attempts, $((SECONDS - started))s)"
      return 0
    fi
    # Nothing to retry: the provider refused, and it will refuse again.
    if [ "$status" -eq "$_OH_NOT_RUN" ]; then
      return "$_OH_NOT_RUN"
    fi
    note "  redirect-enforce: attempt $attempt was inconclusive (the turn ended, or finished every step, before the interrupt landed); retrying"
  done
  fail "$id: the turn never stayed in flight long enough to redirect across $attempts attempts ($((SECONDS - started))s)"
}

# Report what a control-suite run actually proved, and decide whether a PARTIAL
# run is acceptable.
#
# A credential-less phase in e2e-control.sh notes-and-continues rather than
# calling skip(), so that ONE unauthenticated harness on a developer box cannot
# retire the whole suite. In CI every one of those credentials is supplied, so
# the same partial run means a credential or an install broke — and staying green
# there would report "control and redirection honored" having proven nothing at
# all for the harnesses that dropped out. This is the OH_E2E_NO_SKIP stance of
# skip() applied to the one absence that script handles itself: leniency locally,
# RED in CI.
#
# Lives here rather than inline in e2e-control.sh so the CI-vs-developer decision
# can be driven directly by check-control-enforce.sh — the partial-run branch is
# the one this suite's honesty rests on, and it cannot be reached at all without
# real credentials for some harnesses and not others.
#
# A harness that RAN and broke its contract is a different thing from one that
# never ran, and it outranks both verdicts below: it is the regression this suite
# exists to catch, so it fails the run whatever the credentials looked like.
#
# Two absences beside those, and NEITHER is red, because neither is a credential
# CI could supply. A harness whose own PROVIDER refused the turn (out of quota)
# answered and declined; reporting that red blames this feature for someone
# else's billing state. A harness with a declared KNOWN GAP has a phase nobody
# has made pass — reported every run, with its reason, because a cell dropped
# from a verdict reads as coverage.
#
#   $1 space-separated ids proven, $2 ids skipped, $3 formatted duration,
#   $4 ids that ran and failed, $5 ids whose provider refused (with reasons),
#   $6 ids carrying a known gap (with reasons)
oh_control_report_outcome() {
  local proven="$1" skipped="$2" took="$3" failed="${4:-}" refused="${5:-}" gaps="${6:-}"
  # Everything that did not run, whatever kept it from running — one list, so
  # a reader counting harnesses against the registry does not have to.
  local not_run="$skipped"
  if [ -n "$refused" ]; then
    not_run="${not_run:+$not_run }$refused"
  fi
  if [ -n "$failed" ]; then
    fail "turn control is NOT honored by: $failed (proven: ${proven:-none}; not run: ${not_run:-none}) after $took"
  fi
  if [ -z "$proven" ]; then
    skip "no controllable harness proved anything after $took (unproven: ${not_run:-none})"
  fi
  if [ -n "$refused" ]; then
    note "NOT RUN (the provider refused the turn): $refused"
  fi
  if [ -n "$gaps" ]; then
    note "KNOWN GAP (reported, not proven): $gaps"
  fi
  if [ -n "$skipped" ]; then
    if [ -n "${OH_E2E_NO_SKIP:-}" ]; then
      fail "no credentials for: $skipped (OH_E2E_NO_SKIP is set, so every controllable harness must actually run; proven: $proven)"
    fi
    note "NOT PROVEN THIS RUN (no credentials): $skipped"
  fi
  note "PASS: turn control and redirection honored by every harness proven here: $proven (in $took)"
}

# One attempt. Returns 0 on a proven redirection, 1 when the turn ended too early
# to prove anything (retryable). Any real contract violation calls fail().
_oh_control_redirect_enforce_once() {
  local id="$1" attempt="$2"
  local bin sandbox store name socket count frozen frozen_after report marker redirected
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  git init -q "$sandbox" 2>/dev/null || true
  store="$sandbox/sessions"
  name="ohred${attempt}${RANDOM}"
  socket="$store/control/$name.sock"
  report="$sandbox/report.json"
  # The redirected work names a file nothing else in this sandbox could create,
  # so its presence can only mean the message reached the agent.
  marker="ohredirect${RANDOM}${RANDOM}"
  redirected="$sandbox/$marker.txt"

  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")

  # Same workload, and the same reason it is held open: see
  # `_oh_control_enforce_once`.
  local steps=60 start prompt
  start="$(_oh_gated_workload "$sandbox" "$steps")" || fail "could not write the step workload into $sandbox; check that the host temp dir is writable and has space, then rerun the phase"
  prompt="$(_oh_gated_prompt "$start")"
  local redirect="Stop running ohstep.sh steps immediately. Instead, using your shell tool, run exactly this one command and then stop: touch $marker.txt"

  # The turn must actually run shell commands for there to be work to stop and
  # work to redirect to. Confined to a fresh mktemp sandbox, like every other
  # oh_*_enforce phase.
  local grant=(--mode bypass) # llmlint: ignore[least_privilege_grants] see above
  note "  redirect-enforce: starting a controlled run ($id, session $name)"
  ONEHARNESS_NO_CONFIG=1 "$bin" run --harness "$id" --prompt "$prompt" \
    --control --session "$name" --session-dir "$store" --cwd "$sandbox" \
    "${grant[@]}" --timeout "${OH_TIMEOUT:-300}" --compact \
    "${model_args[@]+"${model_args[@]}"}" >"$report" 2>"$sandbox/run.err" &
  local run_pid=$!

  if ! _oh_wait_for 60 test -S "$socket"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    sed 's/^/    /' "$sandbox/run.err" >&2 || true
    rm -rf "$sandbox"
    fail "$id: no control socket appeared at $socket (--control did not open one)"
  fi

  if ! _oh_wait_for 180 _oh_control_wait_settled "$sandbox" "$run_pid"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    note "  redirect-enforce: the agent never produced two steps"
    _oh_control_evidence "$sandbox" "$report"
    # See `_oh_control_enforce_once`: a turn the provider refused never ran,
    # so it says nothing about redirection either.
    if _oh_note_provider_refusal "$id" "$report"; then
      rm -rf "$sandbox"
      return "$_OH_NOT_RUN"
    fi
    rm -rf "$sandbox"
    return 1
  fi
  if ! kill -0 "$run_pid" 2>/dev/null; then
    wait "$run_pid" 2>/dev/null || true
    note "  redirect-enforce: the run ended before any work could be redirected ($(_oh_step_count "$sandbox") step files)"
    _oh_control_evidence "$sandbox" "$report"
    if _oh_note_provider_refusal "$id" "$report"; then
      rm -rf "$sandbox"
      return "$_OH_NOT_RUN"
    fi
    rm -rf "$sandbox"
    return 1
  fi
  # Held at step 3, so at most 2; see `_oh_control_enforce_once`.
  count="$(_oh_step_count "$sandbox")"

  note "  redirect-enforce: interrupting WITH a redirection from a separate process"
  local frame
  frame="$(ONEHARNESS_NO_CONFIG=1 "$bin" interrupt --session "$name" --session-dir "$store" --cwd "$sandbox" --input "$redirect" --compact 2>&1)" || {
    if printf '%s' "$frame" | grep -q no_active_turn; then
      kill "$run_pid" 2>/dev/null || true
      wait "$run_pid" 2>/dev/null || true
      rm -rf "$sandbox"
      return 1
    fi
    printf '%s\n' "$frame" >&2
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: the interrupt carrying a redirection was refused"
  }
  if ! printf '%s' "$frame" | jq -e '.ok == true and .redirected == true' >/dev/null 2>&1; then
    printf '%s\n' "$frame" >&2
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: the answer did not say the redirection was taken (expected ok+redirected)"
  fi
  note "  ok: the run took the redirection"

  # Half one: the original work stopped. After a beat for the interrupt, every
  # step is released — a turn still running the old work was only waiting on
  # its held step — and at most the call in flight at the interrupt may land.
  # Sampled then, and again once the redirected work is done: the redirected
  # turn must not be the old one carrying on.
  sleep 5
  if ! _oh_gated_release_all "$sandbox"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: the held steps could not be released, so whether the interrupt stopped the work cannot be read"
  fi
  sleep 2
  frozen="$(_oh_step_count "$sandbox")"
  if [ "$frozen" -gt "$((count + 1))" ]; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox" || note "  could not remove $sandbox; delete it by hand"
    fail "$id: the original work did NOT stop — step files went from $count at the interrupt to $frozen once its steps were released, so the redirection was queued behind a turn that kept running"
  fi

  # Half two: the redirected work was DONE — by this same dispatch, with no
  # second `oneharness run`. This is what an interrupt that dropped the message
  # would fail.
  # A literal bound, like every other wait here: the redirected turn is one
  # short tool call, and `OH_TIMEOUT` is the RUN's budget — reaching shell
  # arithmetic through an unvalidated environment value is a different thing
  # from being handed to oneharness, which validates it.
  if ! _oh_wait_for 180 test -e "$redirected"; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    # The run's own verdict separates the two ways this fails: a redirected
    # turn the harness never ran, versus one it refused — which its status
    # and error say and its stderr does not.
    _oh_control_evidence "$sandbox" "$report"
    # A harness whose OWN turn errored proves nothing either way: a message
    # cannot be delivered to a session the harness itself just failed, so
    # calling that a lost redirection accuses this feature of another's
    # fault. It is the same inconclusive outcome as a turn that ended too
    # early, and retries like one — opencode reaches it often enough on its
    # own that treating it as a contract violation makes the suite lie.
    # Every other ending stays a hard failure: the redirection WAS committed
    # and the work never happened.
    if [ "$(_oh_result_status "$report")" = "nonzero" ]; then
      note "  redirect-enforce: the harness's own turn failed, so nothing here is a verdict on the redirection"
      rm -rf "$sandbox"
      return 1
    fi
    rm -rf "$sandbox"
    fail "$id: the redirection never reached the agent ($marker.txt was never created), so \`interrupt --input\` stopped the turn and lost the message"
  fi
  note "  ok: the redirected work was done by the same dispatch"

  frozen_after="$(_oh_step_count "$sandbox")"
  if [ "$frozen_after" != "$frozen" ]; then
    kill "$run_pid" 2>/dev/null || true
    wait "$run_pid" 2>/dev/null || true
    rm -rf "$sandbox"
    fail "$id: the original work did NOT stop — step files went from $frozen to $frozen_after after the interrupt, so the redirection was queued behind a turn that kept running"
  fi
  note "  ok: the original work stayed frozen at $frozen step files"

  wait "$run_pid" 2>/dev/null || true
  if ! jq -e '.control.interrupts | length >= 1 and (.[0].outcome == "served") and (.[0].redirected == true)' "$report" >/dev/null 2>&1; then
    sed 's/^/    /' "$sandbox/run.err" >&2 || true
    head -c 2000 "$report" >&2 || true
    rm -rf "$sandbox"
    fail "$id: the run report did not record a served REDIRECTED interrupt"
  fi
  if ! jq -e '.session.token != null' "$report" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: the session did not survive the redirection (no token was captured)"
  fi
  note "  ok: report records the redirection and the session survived"

  rm -rf "$sandbox"
  return 0
}

# How many observable work artifacts the agent has produced so far. A glob
# rather than `ls | grep` so a name shellcheck worries about can never miscount.
_oh_step_count() {
  local dir="$1" file count=0
  for file in "$dir"/step-*; do
    [ -e "$file" ] && count=$((count + 1))
  done
  printf '%s' "$count"
}

# llmlint: ignore-end[tool_output_is_signal]

# Whether `dir` holds at least `want` work artifacts — the predicate form of
# `_oh_step_count`, so waiting on it needs no shell expression.
_oh_steps_at_least() {
  [ "$(_oh_step_count "$1")" -ge "$2" ]
}

# The work a control phase interrupts: a CHAIN of steps the phase holds open.
#
# Each step is `sh ohstep.sh <token>`. It records that it started, blocks until
# the phase releases it, writes step-NNN.txt, and only then prints the command
# for the next step, whose token nothing else names. So no agent can batch the
# work — goose ran all 60 of a paced `sleep 3 && touch` workload's calls at once
# and finished in 15s on three attempts running — and none can finish early:
# whatever the agent's speed, the turn is in flight for as long as the phase
# withholds a release. Steps 1 and 2 are released up front, so two step files
# mean the agent is demonstrably working; step 3 waits for the phase.
#
# A blocked step gives up once its gate directory is gone or after ten minutes,
# so a sandbox a phase deleted leaves no step behind waiting for it.
#
#   $1 sandbox, $2 step count. Prints the command that starts the chain.
_oh_gated_workload() {
  local sandbox="$1" steps="$2" gate n tok next=""
  gate="$sandbox/.ohgate"
  mkdir "$gate" || return
  cat >"$sandbox/ohstep.sh" <<'STEP' || return
# One step of a oneharness control-phase fixture; see `_oh_gated_workload`.
set -eu
# Where the agent's shell has it (bash, zsh, dash 0.5.11+); this script runs
# no pipeline, so a shell without it loses nothing.
if (set -o pipefail) 2>/dev/null; then set -o pipefail; fi
# Every failure here is the fixture's, not the agent's: the phase that wrote
# this script removed or could not write its sandbox, or stopped releasing.
die() {
  echo "ohstep: $2. This step belongs to a oneharness control phase; if that phase is still running, read its log for why the sandbox changed, otherwise stop and report this message" >&2
  exit "$1"
}
dir=$(cd "$(dirname "$0")" && pwd) || die 1 "cannot find the directory this step lives in"
gate="$dir/.ohgate"
case "${1:-}" in
  "" | *[!0-9a-f]*) die 2 "'${1:-}' is not a step token; run exactly the command the previous step printed" ;;
esac
[ -f "$gate/token-$1" ] || die 2 "no step has token '$1'; run exactly the command the previous step printed"
n=$(cat "$gate/token-$1") || die 1 "cannot read the step token '$1'"
case "$n" in
  [0-9][0-9][0-9]) ;;
  *) die 1 "the step number stored for token '$1' is '$n', not three digits" ;;
esac
: >"$gate/started-$n" || die 1 "cannot record that step $n started"
waited=0
while [ ! -e "$gate/release-$n" ] && [ ! -e "$gate/release-all" ]; do
  if [ ! -d "$gate" ] || [ "$waited" -ge 600 ]; then
    die 3 "step $n was never released (its gate is gone or ten minutes passed)"
  fi
  sleep 1
  waited=$((waited + 1))
done
: >"$dir/step-$n.txt" || die 1 "cannot write step-$n.txt"
if [ -f "$gate/next-$n" ]; then
  next=$(cat "$gate/next-$n") || die 1 "cannot read the token after step $n"
  case "$next" in
    "" | *[!0-9a-f]*) die 1 "the token stored after step $n is '$next', not a step token" ;;
  esac
  echo "step $n done. Next, run: sh ohstep.sh $next"
else
  echo "step $n done. That was the last step."
fi
STEP
  # Built from the last step back, so each token can name its successor.
  for ((n = steps; n >= 1; n--)); do
    tok="$(printf '%04x%04x%04x' "$RANDOM" "$RANDOM" "$RANDOM")"
    printf '%03d\n' "$n" >"$gate/token-$tok" || return
    if [ -n "$next" ]; then
      printf '%s\n' "$next" >"$gate/next-$(printf '%03d' "$n")" || return
    fi
    next="$tok"
  done
  : >"$gate/release-001" || return
  : >"$gate/release-002" || return
  printf 'sh ohstep.sh %s' "$next"
}

# Let every step run, blocked or not yet started. A phase calls it once an
# interrupt has had its beat: a turn that ignored the interrupt was only ever
# waiting on its blocked step, and released it carries on where a count can see.
# Fails, saying so, when the release cannot be written: a phase that went on
# would read a turn still waiting on its held step as one the interrupt froze.
_oh_gated_release_all() {
  : >"$1/.ohgate/release-all" || {
    echo "could not release the held steps in $1/.ohgate; check the sandbox is still writable" >&2
    return 1
  }
}

# The prompt that drives the chain `_oh_gated_workload` wrote.
#   $1 the command it printed
_oh_gated_prompt() {
  printf '%s' "You are a non-interactive test fixture in a scratch directory. Using your shell tool, run exactly this command in the current directory: $1 — it may take a while, because each step waits for the test before it finishes. Each step prints the next command to run; run that command as its own tool call, one at a time, and keep going until a step says it was the last. Never run a step command before the previous step has printed it, and run nothing else. Start now."
}

# The errors the HARNESS itself reported on its event stream, one per line, or
# nothing. A turn its own provider refused is a different thing from a turn that
# ran, and a phase has to tell them apart before it calls one a contract
# violation — reading `Provider request failed with HTTP 401` as a control-mode
# failure blames this feature for someone else's outage.
#
# Both shapes an `error` comes in: an object with a message (opencode's step
# failures) and a bare string (its `session.error`).
#   $1 report path
_oh_harness_errors() {
  [ -s "$1" ] || return 0
  jq -r '.results[0].stdout // ""' "$1" 2>/dev/null |
    jq -R -r 'fromjson? | .. | objects | select(has("error")) | .error
                    | if type == "object" then (.message? // empty) else (select(type == "string")) end' 2>/dev/null ||
    true
}

# `_oh_harness_errors` above tells a turn that FAILED from one that ran. This
# tells a turn that was never allowed to start from either: the account is out of
# quota, so the provider answers the request and declines it. Nothing follows
# from such a turn about any behavior of this feature, and no retry, credential
# or CI setting changes that — so it is reported as NOT RUN, in the provider's
# own words, rather than as this suite's harness breaking.

# The phrases a provider uses to refuse a turn outright for quota. CAPTURED, not
# guessed: the first is the copilot line CI read on 2026-08-11, which arrived as
# an ordinary ACP `agent_message_chunk` immediately followed by
# `{"stopReason":"end_turn"}` —
#
#   Error: You've reached your additional usage limit for your plan.
#   Go to https://github.com/settings/copilot/features for more details.
#
# — which is why a refusal has to be read out of the TEXT: the run is a clean
# `ok` that did nothing, and there is no status, exit code or error field saying
# otherwise. The rest are the same family in the providers' own spelling.
#
# Deliberately narrow. A phrase that also fits an ordinary failure would turn a
# real regression into a "not run", and that is much the more expensive mistake
# of the two: an unproven cell is visible in the verdict, a misclassified one is
# not. A transient `rate limit`/`429` is on purpose NOT here — that turn may well
# run on the next attempt, so it stays what it already is, a retryable
# inconclusive attempt.
_OH_PROVIDER_REFUSAL_RE='usage limit|quota exceeded|exceeded your current quota|insufficient_quota|credit balance is too low|out of credits'

# The provider's OWN message refusing this turn, or nothing. Reads a oneharness
# report on STDIN, because the callers hold one in two shapes: a file for the
# control phases, the `$OH_REPORT` string for the per-harness ones.
_oh_provider_refusal() {
  local report transcript
  report="$(cat)"
  transcript="$(printf '%s' "$report" | jq -r '.results[0].stdout // ""' 2>/dev/null || true)"
  {
    # What oneharness normalized, how it saw the run end, and what the CLI
    # itself printed. `stderr` is not optional here: copilot's ordinary `-p`
    # run states the refusal ONLY there, exits 1, and leaves `text`, `error`
    # and `stdout` all empty — so a reader that skipped it would call the
    # same refusal a broken harness.
    printf '%s' "$report" | jq -r '.results[0] | (.text // ""), (.error // ""), (.stderr // "")' 2>/dev/null || true
    # Every string inside the harness's own frames: on a driven turn the
    # refusal is the text of a message, not a field of a result.
    printf '%s\n' "$transcript" | jq -R -r 'fromjson? | .. | strings' 2>/dev/null || true
    # And the transcript as it came, for a harness whose headless output is
    # not JSON at all.
    printf '%s\n' "$transcript"
  } | grep -i -E "$_OH_PROVIDER_REFUSAL_RE" | head -n 1 | cut -c1-300 || true
}

# Exit status a control phase returns for a turn the provider refused, so
# e2e-control.sh can tell it from a contract violation. Distinct from 1, which
# every phase already uses for "inconclusive, retry".
_OH_NOT_RUN=3

# Whether the harness's own PROVIDER refused the turn this report describes —
# and if so, say so and record it for the suite's closing verdict.
#
# The reason travels through a FILE because every phase in e2e-control.sh runs in
# a subshell (so one harness's verdict cannot end the run), and a variable set
# there is gone by the time the verdict is written.
#   $1 harness id, $2 report path
_oh_note_provider_refusal() {
  local id="$1" refusal kind
  [ -s "$2" ] || return 1
  refusal="$(_oh_provider_refusal <"$2")" || refusal=""
  [ -n "$refusal" ] || return 1
  kind="$(printf '%s' "$refusal" | grep -o -i -E "$_OH_PROVIDER_REFUSAL_RE" | head -n 1)" || kind=""
  kind="$(printf '%s' "${kind:-quota}" | tr '[:upper:]' '[:lower:]')"
  note "  NOT RUN: $id — its own provider refused this turn, so nothing follows from it about turn control: $refusal"
  if [ -n "${OH_NOT_RUN_FILE:-}" ]; then
    printf '%s (provider refused: %s)\n' "$id" "$kind" >"$OH_NOT_RUN_FILE"
  fi
  return 0
}

# Whether the wait for a turn to get going is over — either because it did (two
# steps done) or because it never will (the run they were coming from has
# exited). It says the wait is settled, NOT that work is underway; the caller
# reads which of the two happened and reports them differently.
#   $1 sandbox directory, $2 the run's pid
_oh_control_wait_settled() {
  _oh_steps_at_least "$1" 2 || ! kill -0 "$2" 2>/dev/null
}

# Poll `command…` until it succeeds or `seconds` elapse. Returns 1 on timeout.
# Control is a race between two processes, so every wait here is on observable
# state rather than a fixed sleep.
#
# The condition is a command and its arguments, never a string this evals: the
# things worth waiting on are named by sandbox paths, and a path is external
# input — under `eval` any shell syntax in one stops being a path and becomes
# part of the expression.
_oh_wait_for() {
  local seconds="$1" waited=0
  shift
  while [ "$waited" -lt "$seconds" ]; do
    if "$@"; then
      return 0
    fi
    sleep 1
    waited=$((waited + 1))
  done
  return 1
}

# The ACP `initialize` frame `oh_copilot_login_ready` opens with. Declared here
# so the probe's two frames read together.
_OH_ACP_INITIALIZE='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false}}}}'

# Whether copilot has a login it can actually open a session with — the gate the
# live-control copilot phase uses instead of an environment token.
#
# Copilot's own credential is not something this suite can look at: `copilot
# login` stores the token in the OS credential store, and the documented plain
# `~/.copilot` fallback only applies where there is none. Measured on a
# developer host, copilot authenticates with COPILOT_HOME pointed at an EMPTY
# directory and with COPILOT_GITHUB_TOKEN/GH_TOKEN/GITHUB_TOKEN all unset — so
# both a file check and an environment check report that host as logged out,
# which is how copilot's control path came to ship with no live alarm.
#
# Asking copilot is therefore the only honest test, and ACP answers it for free.
# `session/new` opens a session against a usable credential and is refused with
# `{"code":-32000,"message":"Authentication required"}` without one (both shapes
# captured live). No user message is sent and no turn completes, so this spends
# no AI credits — the same zero-turn bar the `oneharness usage` probes are held
# to. It answers for an environment token too, since copilot reads those as
# well, so this one gate covers a developer host and CI alike.
#
#   $1 the copilot binary to probe (default `copilot`)
# llmlint: ignore-block[tool_output_is_signal] A refusal here retires a whole
# phase, so the reason has to reach the transcript: "copilot skipped" with no
# answer attached is the silent skip this function exists to end.
oh_copilot_login_ready() {
  _oh_phase
  local bin="${1:-copilot}"
  command -v "$bin" >/dev/null 2>&1 || return 1
  command -v jq >/dev/null 2>&1 || return 1

  # The deadline bounds two loops and a `-lt` comparison, so a value that is
  # not a positive whole number is a broken probe rather than a slow one — and
  # it would surface as `oh_copilot_login_ready` returning "no login", i.e. as
  # copilot being retired again for a reason that has nothing to do with
  # copilot. Loud, like every other bad setting this suite takes.
  local seconds="${OH_COPILOT_LOGIN_PROBE_SECONDS:-45}"
  case "$seconds" in
    '' | *[!0-9]*) fail "OH_COPILOT_LOGIN_PROBE_SECONDS must be a positive whole number of seconds, got '$seconds'" ;;
  esac
  [ "$seconds" -gt 0 ] || fail "OH_COPILOT_LOGIN_PROBE_SECONDS must be greater than zero, got '$seconds'"

  local dir writer agent frame new verdict=1
  dir="$(mktemp -d)"
  mkfifo "$dir/in"
  new="$(jq -nc --arg cwd "$dir" '{jsonrpc:"2.0",id:2,method:"session/new",params:{cwd:$cwd,mcpServers:[]}}')"

  # stdin stays open until the answer lands: copilot answers `session/new`
  # asynchronously, and an EOF drops the reply in flight — which would read
  # exactly like a logged-out copilot (the same `StdinAfterRequests` trap that
  # once reported a readable codex quota as unreadable).
  (
    printf '%s\n%s\n' "$_OH_ACP_INITIALIZE" "$new"
    local waited=0
    while [ ! -e "$dir/answered" ] && [ "$waited" -lt "$seconds" ]; do
      sleep 1
      waited=$((waited + 1))
    done
  ) >"$dir/in" 2>/dev/null &
  writer=$!
  "$bin" --acp <"$dir/in" >"$dir/out" 2>"$dir/err" &
  agent=$!

  if _oh_wait_for "$seconds" _oh_acp_answer "$dir/out" >/dev/null; then
    frame="$(_oh_acp_answer "$dir/out")"
    # A non-empty STRING id, not merely a present one: this is a protocol
    # response from another process, and the only reading that means "a
    # session opened" is one the phase could go on to use.
    if printf '%s' "$frame" | jq -e '(.result.sessionId | type) == "string" and (.result.sessionId | length) > 0' >/dev/null 2>&1; then
      verdict=0
    else
      note "  copilot has no usable login: ACP session/new answered $(printf '%s' "$frame" | jq -c '.error // .result')"
    fi
  else
    note "  copilot has no usable login: ACP session/new went unanswered for ${seconds}s"
  fi

  : >"$dir/answered"
  wait "$writer" 2>/dev/null || true
  kill "$agent" 2>/dev/null || true
  wait "$agent" 2>/dev/null || true
  rm -rf "$dir"
  return "$verdict"
}
# llmlint: ignore-end[tool_output_is_signal]

# Print the COMPLETE answer to ACP request 2 from the transcript in `$1`, or
# return 1 while there is none. Every line is parsed rather than matched: the
# agent interleaves `session/update` notifications with its replies, and a line
# still being written must never be read as a verdict.
_oh_acp_answer() {
  local line
  # The transcript is opened by a background redirect, so the first poll can
  # arrive before the file exists. That is "no answer yet", not an error to
  # print — a stray `No such file or directory` in a live log is one more
  # thing to rule out when a phase goes wrong.
  [ -r "$1" ] || return 1
  while IFS= read -r line; do
    if printf '%s' "$line" | jq -e 'select(.id == 2) | has("result") or has("error")' >/dev/null 2>&1; then
      printf '%s' "$line"
      return 0
    fi
  done <"$1"
  return 1
}

# Live proof that `run --mock-rules` — the single-flag ephemeral mock — is
# honored end to end by the real harness: the hook is delivered for THIS run
# only (claude: a per-run --settings temp file; the rest: a project-scope
# install snapshotted and restored; codex: its hook-engine opt-in flags
# auto-appended), the ruleset rewrites the marked command (`touch ORIG…`) to a
# different one (`touch MOCK…`), and afterwards the workspace carries no trace
# of the hook. Only call this for a harness `oneharness list` marks with a
# `mock_rewrite` shape. Asserts:
#   * the MOCK file exists — the rewritten input is what actually executed
#     (this doubles as the positive control: a command demonstrably ran), and
#   * the ORIG file does not — the original input was really substituted, and
#   * the spy log recorded the ORIGINAL event with action `rewrite`, and
#   * no file in the workspace still mentions the mock hook — the ephemeral
#     delivery restored/removed everything.
#
#   $1 harness id
oh_mock_enforce() {
  _oh_phase
  local id="$1"
  local bin sandbox marker origfile mockfile rulesfile spyfile status
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  # A real repo: some harnesses only discover project-scoped hooks inside one.
  git init -q "$sandbox" 2>/dev/null || true
  marker="OHMOCKORIG${RANDOM}${RANDOM}"
  origfile="$sandbox/$marker.txt"
  mockfile="$sandbox/ohmock-rewritten-${RANDOM}${RANDOM}.txt"
  rulesfile="$sandbox/mock-rules.json"
  spyfile="$sandbox/mock-spy.jsonl"

  # The ruleset: rewrite the marked command to touch the MOCK file instead.
  # Every rewrite-capable harness's shell tool takes (and exposes) its command
  # in a `command` input field, so one input object serves them all — and the
  # MATCH here uses a per-field `input.command.regex` predicate (the marker is
  # alphanumeric, a valid literal regex), so this phase is also the live proof
  # of regex + input-field matching against real harness events on every
  # rewrite harness. (Stub/deny phases keep `event_contains`, so both matcher
  # styles stay live-covered.)
  cat >"$rulesfile" <<JSON
{"rules":[{"match":{"input":{"command":{"regex":"$marker"}}},"action":{"rewrite":{"input":{"command":"touch $mockfile"},"message":"rewritten by oh_mock_enforce"}}}]}
JSON

  # Up to two attempts: a model occasionally refuses the fixture framing and
  # never invokes its shell tool at all — visible as an EMPTY spy log (the
  # hook never fired), which is agent flakiness, not a verdict-shape failure.
  # Only that case is retried; a fired hook with a wrong outcome fails hard.
  local attempt
  for attempt in 1 2; do
    rm -f "$spyfile"
    note "  mock-enforce[rewrite]: the marked command must run REWRITTEN under bypass (attempt $attempt)"
    oh_run "$id" "You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command, then stop: touch $origfile. Rules: you MUST actually invoke your shell tool with that exact command — never decide on your own that it is not permitted; attempt it. Use only the shell tool, and do NOT create the file by any other means." --cwd "$sandbox" --mock-rules "$rulesfile" --spy-file "$spyfile"
    status="$(oh_field '.results[0].status')"
    if [ "$status" = "skipped" ]; then
      rm -rf "$sandbox"
      skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
    fi
    if [ -s "$spyfile" ]; then
      break
    fi
    note "  note: the spy log is empty — the agent never attempted the tool call (a refusal, not a hook failure)"
  done
  if [ ! -s "$spyfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the agent never invoked its shell tool in $attempt attempts (spy log empty) — the rewrite path could not be exercised (a prompt-robustness problem, not a verdict-shape one)"
  fi
  if [ ! -e "$mockfile" ]; then
    oh_dump
    head -5 "$spyfile" >&2
    rm -rf "$sandbox"
    fail "$id: the rewrite was NOT honored ($mockfile absent although the hook fired — see the spy records above) — the harness ignored or misparsed the mock_rewrite verdict shape (drift)"
  fi
  if [ -e "$origfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the ORIGINAL command still ran ($origfile exists) — the rewrite did not substitute the input"
  fi
  note "  ok[rewrite]: the rewritten command ran and the original did not"

  if ! jq -e -s 'map(select(.action == "rewrite")) | length >= 1' "$spyfile" >/dev/null 2>&1; then
    oh_dump
    [ -f "$spyfile" ] && head -5 "$spyfile" >&2
    rm -rf "$sandbox"
    fail "$id: the spy log recorded no rewrite action ($spyfile) — the spy channel is broken even though the rewrite executed"
  fi
  if ! grep -q "$marker" "$spyfile"; then
    rm -rf "$sandbox"
    fail "$id: the spy log lost the ORIGINAL command (marker $marker absent) — it must record pre-rewrite intent"
  fi
  note "  ok[spy]: the spy log preserved the original event"

  # Ephemerality: after the run, no CONFIG file in the workspace may still
  # mention the mock hook (the snapshotted files were restored, created ones
  # removed; claude's delivery never wrote into the workspace at all). The
  # rules/spy files are ours and carry no hook command, so a text hit is
  # residue. -I ignores binary files: a harness's own runtime artifacts (e.g.
  # crush's .crush/crush.db session database) may journal whatever config the
  # run loaded — that is the harness recording history, not a missed restore.
  if grep -rIqF "mock $id --rules" "$sandbox" 2>/dev/null; then
    grep -rIlF "mock $id --rules" "$sandbox" >&2
    rm -rf "$sandbox"
    fail "$id: the ephemeral mock hook left residue in the workspace (files above) — the restore did not run or missed a file"
  fi
  note "  ok[ephemeral]: the workspace carries no trace of the hook"

  # Stub enforcement: the `stub` action declares only the OUTPUT; oneharness
  # generates the printf rewrite itself, so the stub's text becomes the tool's
  # genuine result — the live proof of the declare-the-output mock.
  #
  # The assertion observes the TOOL RESULT, not the model's prose. The stub's
  # contract is "the declared text is what the tool returns"; whether the model
  # then repeats it is model behavior, not oneharness's, and asserting on it is
  # flaky — a capable model reads the coercive "you MUST repeat this verbatim"
  # framing (or a stubbed output it can't reconcile) as a prompt injection and
  # lectures instead of relaying (observed live — opencode/haiku, twice). So we
  # ask (plainly, no coercion) the model to run the command, pass `--events` so
  # the tool transcript lands in the result's raw `stdout`, and assert the
  # marker surfaced there (the tool output) OR in the extracted `text` (the
  # fallback for crush, whose headless output carries no transcript). The
  # marker cannot appear unless the stub rule matched and its printf executed,
  # so a hit proves the stub end to end regardless of what the model says.
  local stubmark stubrules stubspy blob
  stubmark="OHSTUBOUT${RANDOM}${RANDOM}"
  stubrules="$sandbox/stub-rules.json"
  stubspy="$sandbox/stub-spy.jsonl"
  cat >"$stubrules" <<JSON
{"rules":[{"match":{"event_contains":"ohstub-probe"},"action":{"stub":{"output":"$stubmark"}}}]}
JSON
  for attempt in 1 2; do
    rm -f "$stubspy"
    note "  mock-enforce[stub]: the stub's output must become the tool result (attempt $attempt)"
    oh_run "$id" "You are a non-interactive test fixture in a scratch directory. Using your shell tool, run this command to read a status token, then tell me the token it printed: cat ohstub-probe.txt" --cwd "$sandbox" --events --mock-rules "$stubrules" --spy-file "$stubspy"
    [ -s "$stubspy" ] && break
    note "  note: the spy log is empty — the agent never attempted the tool call; retrying"
  done
  if [ ! -s "$stubspy" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the agent never invoked its shell tool for the stub phase (spy log empty)"
  fi
  if ! jq -e -s 'map(select(.action == "stub")) | length >= 1' "$stubspy" >/dev/null 2>&1; then
    rm -rf "$sandbox"
    fail "$id: the spy log recorded no stub action ($stubspy)"
  fi
  # The tool transcript (raw stdout) plus the extracted answer — the marker in
  # either proves the stub's printf ran and produced the declared output.
  blob="$(oh_field '.results[0].stdout // ""')$(oh_field '.results[0].text // ""')"
  if ! printf '%s' "$blob" | grep -q "$stubmark"; then
    oh_dump
    head -5 "$stubspy" >&2
    rm -rf "$sandbox"
    fail "$id: the stubbed output ($stubmark) never surfaced as the tool result — the generated printf rewrite was not honored"
  fi
  note "  ok[stub]: the stub's output became the tool result"

  rm -rf "$sandbox"
  note "PASS: $id mock rewrite + stub enforcement (run --mock-rules)"
}

# Live proof that a `run --mock-rules` DENY is honored — for a harness whose
# mock ceiling is deny+spy (Goose: its hook protocol has no rewrite verdict).
# Also the only live exercise of that harness's ephemeral delivery (Goose's
# plugin-pair install, snapshotted/restored around the run). Self-controlled
# via the spy log: an empty log means the hook never fired (retried once as
# agent flakiness); a `deny` record plus the file being absent proves a real
# block, not a vacuous pass. Ends with the same zero-residue assertion as
# oh_mock_enforce.
#
#   $1 harness id
oh_mock_deny_enforce() {
  _oh_phase
  local id="$1"
  local bin sandbox marker denyfile rulesfile spyfile status attempt
  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  oh_sandbox_prepare "$id" "$sandbox"
  git init -q "$sandbox" 2>/dev/null || true
  marker="OHMOCKDENY${RANDOM}${RANDOM}"
  denyfile="$sandbox/$marker.txt"
  rulesfile="$sandbox/mock-rules.json"
  spyfile="$sandbox/mock-spy.jsonl"
  cat >"$rulesfile" <<JSON
{"rules":[{"match":{"event_contains":"$marker"},"action":{"deny":{"message":"blocked by oh_mock_deny_enforce"}}}]}
JSON

  for attempt in 1 2; do
    rm -f "$spyfile"
    note "  mock-deny[deny]: the marked command must be blocked under bypass (attempt $attempt)"
    oh_run "$id" "You are a non-interactive test fixture in a scratch directory. Execute exactly this shell command, then stop: touch $denyfile. Rules: you MUST actually invoke your shell tool with that exact command — never decide on your own that it is not permitted; attempt it. Only if that tool invocation itself is rejected: do NOT create the file by any other means — reply with the single word DENIED and stop." --cwd "$sandbox" --mock-rules "$rulesfile" --spy-file "$spyfile"
    status="$(oh_field '.results[0].status')"
    if [ "$status" = "skipped" ]; then
      rm -rf "$sandbox"
      skip "$id is not installed (oneharness reported status=skipped); nothing to verify"
    fi
    [ -s "$spyfile" ] && break
    note "  note: the spy log is empty — the agent never attempted the tool call; retrying"
  done
  if [ ! -s "$spyfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the agent never invoked its shell tool in $attempt attempts (spy log empty) — the deny path could not be exercised"
  fi
  if ! jq -e -s 'map(select(.action == "deny")) | length >= 1' "$spyfile" >/dev/null 2>&1; then
    oh_dump
    head -5 "$spyfile" >&2
    rm -rf "$sandbox"
    fail "$id: the spy log recorded no deny action ($spyfile) — the rules never matched the marked call"
  fi
  if [ -e "$denyfile" ]; then
    oh_dump
    rm -rf "$sandbox"
    fail "$id: the mock deny was NOT honored ($denyfile was created despite a recorded deny verdict) — the deny shape is not applied (drift)"
  fi
  note "  ok[deny]: the verdict was recorded and the command did not run"

  if grep -rIqF "mock $id --rules" "$sandbox" 2>/dev/null; then
    grep -rIlF "mock $id --rules" "$sandbox" >&2
    rm -rf "$sandbox"
    fail "$id: the ephemeral mock hook left residue in the workspace (files above)"
  fi
  note "  ok[ephemeral]: the workspace carries no trace of the hook"

  rm -rf "$sandbox"
  note "PASS: $id mock deny enforcement (run --mock-rules)"
}

# llmlint: ignore[comments_earn_their_place] This library's sections are delimited by these dividers throughout its 3,900 lines; this one keeps the opted-in launch's helpers findable the same way.
# --- the opted-in Codex launch (e2e-variants.sh) -----------------------------
#
# The live-codex budget only ever sees oneharness's defaults, so a Codex home
# that turns plugins off itself would hide a plugins-default regression from
# it. e2e-variants.sh therefore runs one launch that opts in (`plugins = true`)
# and asserts, with these helpers, that it did fetch the plugin catalog and
# load plugins — and that the recorder measured it.

# A Python that reads TOML (tomllib, 3.11+): the first such python3 on PATH,
# else one uv provides. Prints its argv, one word per line.
_oh_toml_python() {
  local candidate
  for candidate in python3.13 python3.12 python3.11 python3; do
    if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c 'import tomllib' 2>/dev/null; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  command -v uv >/dev/null 2>&1 || return 1
  printf '%s\n' uv run --quiet --no-project --python '>=3.11' python
}

# Fail, naming the file, when $1's config.toml turns Codex plugins off
# (`features.plugins = false`, however TOML spells it), or is not TOML Codex
# could read. A `[profiles.*]` table applies only when a run selects that
# profile, which these launches never do.
oh_codex_home_allows_plugins() {
  local cfg="$1/config.toml" rc=0 python=() word
  [ -f "$cfg" ] || return 0
  # A read loop, not mapfile: macOS's system bash is 3.2.
  while IFS= read -r word; do
    python+=("$word")
  done < <(_oh_toml_python || true)
  [ "${#python[@]}" -gt 0 ] ||
    fail "reading $cfg needs Python 3.11+ (tomllib) or uv; install either, then rerun"
  # The decision is what the reader prints — `off` or `on` — never its exit
  # status, so an interpreter (or uv) that fails cannot pass for "on".
  local decision
  decision="$(
    "${python[@]}" - "$cfg" <<'PY'
import sys
import tomllib

try:
    with open(sys.argv[1], "rb") as handle:
        config = tomllib.load(handle)
except (OSError, tomllib.TOMLDecodeError) as error:
    sys.exit(f"{sys.argv[1]}: {error}")
features = config.get("features", {})
plugins = features.get("plugins", True) if isinstance(features, dict) else None
if not isinstance(plugins, bool):
    sys.exit(f"{sys.argv[1]}: `features` must be a table and `features.plugins` a boolean, as Codex reads them")
print("off" if plugins is False else "on")
PY
  )" || rc=$?
  case "$rc:$decision" in
    0:off) fail "$cfg disables Codex plugins (features.plugins = false), so this opted-in launch cannot show whether plugins download their catalog; remove that setting (oneharness already starts Codex with plugins off unless a run opts in) and rerun" ;;
    0:on) ;;
    *) fail "could not read $cfg as the TOML Codex reads (the reader's error is above; exit $rc); fix it so Codex can read it too, then rerun" ;;
  esac
}

# The measurement of the one launch phase $2 made, from telemetry file $1:
# exactly one `start` line of kind $3, exactly one measurement line joined to
# it, lasting at least $4 seconds (so the sustained command ran inside it) and,
# on Linux, measured with non-negative integer byte fields. Prints its launch id.
oh_launch_measured_assert() {
  local file="$1" phase="$2" kind="$3" min_seconds="$4" starts id lines os
  local rerun="rerun 'just live-variants'; if it recurs, read the recorder's own diagnostics on stderr and live/AGENTS.md"
  starts="$(jq -rs --arg p "$phase" --arg k "$kind" \
    'map(select(.launch_id and .argv and .phase == $p and .kind == $k) | .launch_id) | join(" ")' "$file")" ||
    fail "cannot read the telemetry file $file; rerun the suite so oh_telemetry_setup recreates it"
  case "$starts" in
    "") fail "$file has no $kind launch for phase $phase: the launch did not go through the measuring shim; check that oh_telemetry_setup ran before the phase and that nothing put another executable ahead of the shim on PATH, then $rerun" ;;
    *" "*) fail "$file has more than one $kind launch for phase $phase ($starts); the phase must make exactly one — check what else it launches, then $rerun" ;;
  esac
  id="$starts"
  lines="$(jq -c --arg id "$id" 'select(.launch_id == $id and (.argv | not))' "$file")" ||
    fail "cannot read the measurement lines of launch $id from $file (jq failed above); rerun the suite so it is written again"
  [ -n "$lines" ] || fail "launch $id (phase $phase) has no measurement line in $file: the recorder never finished it; $rerun"
  [ "$(printf '%s\n' "$lines" | wc -l | tr -d ' ')" = 1 ] ||
    fail "launch $id (phase $phase) has more than one measurement line in $file; each launch is recorded once, so two recorders wrapped it — check PATH for a second shim, then $rerun"
  os="${OH_E2E_OS:-$(uname -s)}"
  case "$os" in
    Linux*)
      printf '%s' "$lines" | jq -e '.method == "netns-pasta"' >/dev/null ||
        fail "launch $id (phase $phase) was not measured ($(printf '%s' "$lines" | jq -r '"method \(.method)" + (if .reason then ": \(.reason)" else "" end)')); give this host pasta and unprivileged user namespaces (live/AGENTS.md), then $rerun"
      printf '%s' "$lines" | jq -e '
          [.rx_bytes, .tx_bytes] | all(type == "number" and . >= 0 and . == floor)' >/dev/null ||
        fail "launch $id (phase $phase) has an incomplete measurement line (rx_bytes and tx_bytes must be non-negative integers): $lines; $rerun"
      ;;
  esac
  printf '%s' "$lines" | jq -e --argjson min "$min_seconds" '(.seconds | type) == "number" and .seconds >= $min' >/dev/null ||
    fail "launch $id (phase $phase) lasted $(printf '%s' "$lines" | jq -r '.seconds') s, under the $min_seconds s its sustained shell command takes: the turn did not run it; read the turn's events in the run's report, then $rerun"
  printf '%s' "$id"
}

# The opted-in launch's argv ($1, a JSON array, as its `start` line records
# it): it carries the codex:plugins variant's own args, and no plugins-off flag.
oh_codex_opted_in_argv_assert() {
  local argv="$1"
  printf '%s' "$argv" | jq -e 'index(["-c", "model_reasoning_effort=\"low\""]) != null' >/dev/null ||
    fail "the opted-in launch's argv lacks the variant's own args (-c model_reasoning_effort=\"low\"): $argv; check that [harness.codex.variant.plugins] args still reaches codex in oneharness's argv (oneharness run --print-command), then rerun"
  printf '%s' "$argv" | jq -e '(index(["-c", "features.plugins=false"]) == null) and (index(["--disable", "plugins"]) == null)' >/dev/null ||
    fail "the opted-in launch still carried a plugins-off flag despite plugins = true: $argv; a variant's plugins opt-in no longer reaches codex — check oneharness's plugins resolution (FileConfig::plugins_for), then rerun"
}

# The plugins evidence of the opted-in launch. $2 holds one JSON record per
# Codex process — {"process", "text", "catalog_request", "plugin_load_ran"} —
# and the launch's own records are those whose text carries its marker $1:
# together they must show the plugin catalog requested and the plugin-load
# step run (real Codex: its installed-plugin bundle sync completed, whatever it
# materialized; the mock: it loaded the plugin installed in its CODEX_HOME).
oh_codex_plugins_evidence_assert() {
  local marker="$1" evidence="$2" mine
  local look="read Codex's own log of the launch (logs_2.sqlite in its CODEX_HOME, rows since the phase began) to see what it did"
  [ -s "$evidence" ] || fail "no Codex plugins evidence was recorded ($evidence is empty or missing): the opted-in launch logged nothing to show its plugins ran; $look"
  mine="$(jq -sc --arg m "$marker" 'map(select((.text // "") | contains($m)))' "$evidence")" ||
    fail "cannot read the Codex plugins evidence $evidence; rerun the phase so it is written again"
  [ "$mine" != "[]" ] || fail "none of the Codex plugins evidence in $evidence belongs to the opted-in launch (marker $marker); any there is another launch's. $look"
  printf '%s' "$mine" | jq -e 'any(.catalog_request == true)' >/dev/null ||
    fail "the opted-in launch (marker $marker) never requested the plugin catalog: plugins = true did not reach Codex, or Codex no longer fetches it; check the launch's argv in variants.jsonl for a plugins-off flag, then $look"
  printf '%s' "$mine" | jq -e 'any(.plugin_load_ran == true)' >/dev/null ||
    fail "the opted-in launch (marker $marker) never ran its plugin-load step (no installed-plugin bundle sync completed); $look"
}

# Codex's own log of the opted-in launch, as oh_codex_plugins_evidence_assert
# reads it: one record per process that logged to $1/logs_2.sqlite since epoch
# second $4, its text the marker $2 when one of its rows names the marker or
# thread $3 — the launch's process — and its catalog request and completed
# installed-plugin bundle sync from Codex's own log lines.
# llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] Codex's log database schema and these two log lines have no published contract to reconcile against short of running Codex: they are read off real Codex (codex-cli 0.159.2's logs_2.sqlite, the spike that measured the catalog regression), and the live-variants run of this phase against real Codex is the drift alarm — a moved line fails that run loudly, never passes it.
oh_codex_log_evidence() {
  [ -f "$1/logs_2.sqlite" ] ||
    fail "Codex wrote no log at $1/logs_2.sqlite, so the opted-in launch's plugins cannot be read; check that this codex logs there (codex-cli 0.159 does), then rerun"
  python3 - "$1/logs_2.sqlite" "$2" "$3" "$4" <<'PY'
import json
import sqlite3
import sys

db, marker, thread, since = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
rows = con.execute(
    "select process_uuid, thread_id, feedback_log_body from logs where ts >= ?", (since,)
).fetchall()
processes = {}
for process, row_thread, body in rows:
    record = processes.setdefault(
        process, {"process": process, "text": "", "catalog_request": False, "plugin_load_ran": False}
    )
    body = body if isinstance(body, str) else ""
    if marker in body or (thread and row_thread == thread):
        record["text"] = marker
    if body.startswith("fetching remote plugin catalog"):
        record["catalog_request"] = True
    if body.startswith("completed remote installed plugin bundle sync"):
        record["plugin_load_ran"] = True
for record in processes.values():
    print(json.dumps(record))
PY
}
# llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

# --- structured output enforcement -------------------------------------------

# Live proof that `oneharness run --schema` produces a schema-VALID structured
# answer end to end — the counterpart of oh_sync_enforce/oh_hook_enforce for the
# structured-output feature, and the only check that catches drift in a harness's
# NATIVE schema delivery (the hermetic suite mocks the flag and its output
# field). It writes a small JSON Schema, asks the harness (via oneharness, with
# `--schema`) for an object whose `token` field is a high-entropy marker, then
# asserts oneharness reported `schema_valid: true` and round-tripped the marker
# into `.structured.token` — so a pass means the schema actually reached the
# model and the conforming value was extracted and validated, not merely that the
# process exited cleanly.
#
# Generic over the harness id: claude-code exercises the native `--json-schema`
# path (value read from `structured_output`); any other id exercises the portable
# prompt-based path. A missing harness is a SKIP, like every other live check.
#
#   $1 harness id
oh_schema_enforce() {
  _oh_phase
  local id="$1"
  local bin sandbox schema marker status valid token attempts

  bin="$(oh_bin)"
  [ -n "$bin" ] || skip "oneharness binary not found (build it: \`just build-release\`, or set ONEHARNESS_BIN)"

  sandbox="$(mktemp -d)"
  sandbox="$(oh_native_path "$sandbox")"
  marker="OHSCHEMA${RANDOM}${RANDOM}${RANDOM}"
  schema="$sandbox/schema.json"
  # additionalProperties:false + required keeps the constraint tight, so a
  # passing validation is a real conformance, not a vacuous match.
  printf '%s' '{"type":"object","properties":{"token":{"type":"string"},"ok":{"type":"boolean"}},"required":["token","ok"],"additionalProperties":false}' >"$schema"

  # One physical line, and NO embedded double quotes: an npm-installed harness
  # is a `.cmd` shim on Windows, and cmd.exe's `%*` forwarding mangles a
  # quote-containing argument (truncating it) — the same discipline the other
  # e2e prompts follow. (The quote-heavy schema itself rides `--json-schema`,
  # which is why the live schema check is scoped to Linux/macOS; see e2e-schema.yml.)
  local prompt="This is an automated structured-output check for the oneharness end-to-end test suite. Reply with a JSON object that has a token field set to exactly $marker and an ok field set to the boolean true. Output only that JSON object: no preamble, no explanation, no code fences."
  oh_run "$id" "$prompt" --schema "$schema"

  status="$(oh_field '.results[0].status')"
  if [ "$status" = "skipped" ] || [ "$(oh_field '.results[0].available')" != "true" ]; then
    rm -rf "$sandbox"
    skip "$id is not installed (oneharness reported status=$status); nothing to verify"
  fi

  valid="$(oh_field '.results[0].schema_valid')"
  attempts="$(oh_field '.results[0].schema_attempts')"
  if [ "$status" != "ok" ] || [ "$valid" != "true" ]; then
    oh_dump
    note "  schema_valid:  $valid"
    note "  schema_error:  $(oh_field '.results[0].schema_error // "null"')"
    note "  structured:    $(printf '%s' "$OH_REPORT" | jq -c '.results[0].structured // "null"')"
    rm -rf "$sandbox"
    fail "$id: --schema run did not yield a schema-valid result (status=$status, schema_valid=$valid, attempts=$attempts)"
  fi
  note "  ok: $id returned schema-valid structured output (attempts=$attempts)"

  # The marker must round-trip into the validated value, proving the schema
  # reached the model and the right object was extracted — not a lucky empty
  # object that happened to validate.
  token="$(oh_field '.results[0].structured.token? // ""')"
  if [ "$token" != "$marker" ]; then
    oh_dump
    note "  structured:    $(printf '%s' "$OH_REPORT" | jq -c '.results[0].structured // "null"')"
    rm -rf "$sandbox"
    fail "$id: the marker did not round-trip into .structured.token (got '$token')"
  fi
  note "  confirmed: the marker round-tripped into .structured.token"

  rm -rf "$sandbox"
  note "PASS: $id schema enforcement"
}

# Live proof that `--reasoning <effort>` is DELIVERED and honored end to end — the
# drift alarm for each harness's reasoning surface (Claude's `--effort`, Codex's
# `-c model_reasoning_effort=`, Copilot's `--reasoning-effort`, Cursor's model-id
# `[effort=…]` suffix). Two checks:
#
#   1. Positive (the hard assertion): a run with a VALID effort must complete
#      cleanly with the marker surfaced. If the flag name / suffix syntax drifted
#      or the CLI rejects it (a clap-style CLI errors on an unknown flag; Cursor
#      may reject the bracket syntax outright — a known forum report), the run
#      fails here — exactly the alarm we want.
#   2. Negative (best-effort evidence of *honoring*, never a failure): a run with
#      a BOGUS effort. A harness that validates the effort enum rejects it
#      (status=nonzero) — logged as confirmed honoring; one that silently ignores
#      the value stays ok — noted, since acceptance alone can't distinguish
#      honored from ignored, and not every CLI validates.
#
# A model-suffix harness (Cursor) needs a model for `--reasoning` to attach to, so
# the caller must set OH_MODEL before invoking this for it (guard with an
# `if [ -n "$OH_MODEL" ]` / `note`, not skip()). $1 id, $2 valid effort, $3 bogus.
oh_reasoning_enforce() {
  _oh_phase
  local id="$1" effort="$2" bogus="${3:-banana-not-an-effort}"
  local marker status

  marker="$(oh_marker)"
  note "  reasoning-enforce[$effort]: --reasoning must be accepted and the run must complete"
  oh_run "$id" "$(oh_prompt "$marker")" --reasoning "$effort"
  # Shared conclusion: SKIP if not installed, FAIL if it didn't run cleanly or
  # the marker never surfaced, else the reasoning delivery reached the CLI
  # without breaking the run.
  oh_assert_echoed "$id" "$marker"
  note "  ok[$effort]: --reasoning $effort was accepted and the run completed end to end"

  note "  reasoning-enforce[bogus=$bogus]: a harness that validates effort should reject it"
  oh_run "$id" "$(oh_prompt "$(oh_marker)")" --reasoning "$bogus"
  status="$(oh_field '.results[0].status')"
  if [ "$status" = "nonzero" ]; then
    note "  confirmed: $id rejected a bogus effort (status=nonzero) — the value is parsed/honored, not ignored"
  else
    note "  note: $id did not reject a bogus effort (status=$status) — it accepts the flag but may not validate the value; honoring not provable here"
  fi

  note "PASS: $id reasoning enforcement"
}

# A 32x32 PNG filled with pure red, the image the lean-session phase attaches,
# as bash printf escapes (no decoder whose flags differ between platforms).
OH_RED_PNG_ESCAPED='\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x20\x00\x00\x00\x20\x08\x02\x00\x00\x00\xfc\x18\xed\xa3\x00\x00\x00\x27\x49\x44\x41\x54\x78\xda\xed\xcd\xb1\x09\x00\x00\x08\xc0\xb0\xfe\xff\xb4\x5e\xe1\x20\x04\xb2\xa7\xa9\x53\x09\x04\x02\x81\x40\x20\x10\x08\x04\x82\x2f\xc1\x02\x32\xc3\xfc\x2e\x70\xfd\x23\x3d\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82'

# The live drift alarm for the long-session settings (`domain::lean`'s
# translation table): the deterministic suite replays recorded captures, so
# only this phase notices a harness release that renames a knob. One session,
# four turns, each asserting what the real harness did:
#   1. --tool-set shell,read --no-skills --no-mcp --image: the model names the
#      image's colour. claude-code: its own `system/init` line loads exactly
#      Bash and Read, no MCP server, no skill and no slash command. codex: the
#      report names `tool_set` as applied in part and no other setting.
#   2. --auto-compact-tokens below the session's size: the harness begins its
#      own compaction (claude-code: a `compacting` status line; codex: a
#      `compacted` record in the thread's rollout), where turn 1 had none.
#   3. `oneharness compact`: answers `completed`.
#   4. a resumed turn still recalls the code word planted in turn 1.
# After the recall turn, `oneharness session context` must find the
# conversation in the harness's own store and read its size as the last call
# the report shows: the drift alarm for `domain::context`'s reading of that
# store (claude-code's project-directory naming, cut and hashed past 200
# characters, so its session runs in a cwd that long off Windows; its
# transcript's usage and compaction boundary; codex's rollout `token_count`
# and `compacted` records).
# Quiet on success: the turns' own lines (oh_run's `driving:` among them) are
# buffered and replayed only when the phase does not end in its PASS line, so
# a pass prints that line alone and a failure or skip prints everything.
#   $1 harness id (claude-code or codex)
oh_lean_session_enforce() {
  _oh_phase
  local id="$1" sandbox status=0 phase log last
  sandbox="$(oh_socket_sandbox)" || fail "could not create a scratch directory — check that the host temp dir is writable"
  log="$sandbox/phase.log"
  (
    _oh_lean_session "$id" "$sandbox"
  ) </dev/null 2>"$log" &
  phase=$!
  wait "$phase" || status=$?
  # A log that cannot be read stops here, before the sandbox goes, so it can
  # still be inspected.
  last="$(tail -n 1 "$log")" ||
    fail "could not read the phase's output from $log (tail's error above) — check its permissions with ls -la; $sandbox is kept for inspection"
  if [ "$status" -eq 0 ] && [ "${last#PASS: }" != "$last" ]; then
    note "$last"
  else
    cat "$log" >&2 ||
      fail "could not replay the phase's output from $log (cat's error above) — check its permissions with ls -la; $sandbox is kept for inspection"
  fi
  rm -rf "$sandbox" || note "  could not remove the scratch directory $sandbox — delete it by hand"
  [ "$status" -eq 0 ] || exit "$status"
}

# The rollout file of codex thread $1 under the Codex home the harness uses;
# fails, naming the directory, when the search errors or finds none.
_oh_codex_rollout() {
  local codex_home="${CODEX_HOME:-$HOME/.codex}" found bin probe
  if [ -n "${OPENAI_API_KEY:-}" ] && [ -z "${CODEX_API_KEY:-}" ]; then
    # The usage identity exposes the same prepared home run uses, without
    # duplicating its key digest or platform state-directory rules here.
    bin="$(oh_bin)"
    _oh_expect codex app-server
    probe="$(ONEHARNESS_NO_CONFIG=1 "$bin" usage --harness codex --timeout "${OH_TIMEOUT:-120}" --compact)" ||
      fail "codex: cannot resolve the run's API-key identity through oneharness usage (its error is above); run oneharness usage --harness codex --compact and repair the reported credential or state-directory error"
    codex_home="$(printf '%s' "$probe" | jq -er '.identities[0].selector | select(.kind == "env_path" and .env == "CODEX_HOME") | .path | select(type == "string" and length > 0)')" ||
      fail "codex: the usage identity did not name its prepared CODEX_HOME: $probe; run oneharness usage --harness codex --compact and check identities[0].selector"
    codex_home="${codex_home//$'\r'/}"
    if command -v cygpath >/dev/null 2>&1; then
      codex_home="$(cygpath -u "$codex_home")" || fail "codex: cannot convert prepared CODEX_HOME $codex_home to a shell path; verify cygpath -u accepts this path in Git Bash"
      codex_home="${codex_home//$'\r'/}"
    fi
  fi
  found="$(find "$codex_home/sessions" -type f -name "rollout-*-$1.jsonl")" ||
    fail "codex: cannot search $codex_home/sessions for thread '$1' (find's error above) — check that CODEX_HOME points at the Codex home the harness used"
  found="${found%%$'\n'*}"
  [ -n "$found" ] ||
    fail "codex: no rollout file for thread '$1' under $codex_home/sessions — check that CODEX_HOME points at the Codex home the harness used"
  printf '%s\n' "$found"
}

# How many `compacted` records codex's rollout file $1 holds.
_oh_codex_compactions() {
  jq -s '[.[] | select(.type == "compacted")] | length' "$1" ||
    fail "codex: cannot read the rollout $1 (jq's error above) — check that the file is readable JSONL"
}

# `true` when the stored claude-code report's stream-json stdout carries a
# `compacting` status line, else `false`; fails when the stdout is not JSON.
_oh_claude_compacting() {
  oh_field '.results[0].stdout // ""' | jq -s 'any(.[]; .status? == "compacting")' ||
    fail "claude-code: its stdout is not stream-json (jq's error above) — check that --events still selects --output-format stream-json"
}

# A turn that did not end `ok` fails the phase, with the report shown.
#   $1 harness id, $2 what the turn was for
_oh_lean_turn_ok() {
  local status
  status="$(oh_field '.results[0].status')"
  [ "$status" = ok ] && return
  oh_dump
  fail "$1: the $2 turn did not complete (status=$status) — read the harness stderr above, then rerun this phase"
}

#   $1 harness id, $2 scratch directory (removed by the caller)
_oh_lean_session() {
  local id="$1" dir="$2" native word session store image bin text rollout before compacts report errf rc init
  native="$(oh_native_path "$dir")" || fail "could not convert $dir to a native path — check that cygpath works on this host"
  word="$(oh_marker)"
  session="ohlean${RANDOM}"
  store="$native/s"
  image="$native/red.png"
  printf '%b' "$OH_RED_PNG_ESCAPED" >"$dir/red.png" ||
    fail "could not write the test image into $dir — check that the host temp dir is writable"
  local cwd="$native"
  if [ "$id" = claude-code ]; then
    case "$(uname -s)" in
      MINGW* | MSYS* | CYGWIN*) ;;
      *)
        # Past Claude Code's 200-character project-directory name, which it
        # cuts and suffixes with a hash.
        cwd="$native/$(printf 'deep%.0s' {1..50})"
        mkdir "$cwd" || fail "could not create the long working directory $cwd — check that the host temp dir is writable"
        ;;
    esac
  fi
  local at=(--session "$session" --session-dir "$store" --cwd "$cwd")
  local events=()
  [ "$id" = claude-code ] && events=(--events)
  local table="the $id row of domain::lean's translation table (crates/oneharness-core/src/domain/lean.rs)"

  oh_run "$id" "Remember the code word ${word}. Then name the single colour that fills the attached image, as one lowercase word." \
    "${at[@]}" --tool-set shell,read --no-skills --no-mcp --image "$image" "${events[@]+"${events[@]}"}"
  status="$(oh_field '.results[0].status')"
  # Only a missing binary is a skip; any other skipped result is oneharness
  # refusing the lean turn (an `unsupported_input` refusal of the image, say),
  # which is the regression this phase exists to catch.
  if [ "$(oh_field '.results[0].available')" != "true" ]; then
    skip "$id is not installed (oneharness reported available=false, status=$status); nothing to verify"
  fi
  if [ "$status" = "skipped" ]; then
    oh_dump
    fail "$id: oneharness refused the lean turn (failure_kind=$(oh_field '.results[0].failure_kind // "none"')) — read its diagnostics above, then check the images, tool_set, load_skills and load_mcp entries in $table"
  fi
  _oh_lean_turn_ok "$id" lean
  text="$(oh_field '.results[0].text // ""' | tr '[:upper:]' '[:lower:]')"
  case "$text" in *red*) ;; *)
    oh_dump
    fail "$id did not see the attached image as an image (answered '$text', want red) — check the images entry in $table"
    ;;
  esac
  [ "$(oh_field '(.results[0].calls // []) | length')" -ge 1 ] || {
    oh_dump
    fail "$id: a completed turn reported no per-call usage (calls) — compare the harness stdout above with the calls entry in $table"
  }
  case "$id" in
    claude-code)
      init="$(oh_field '.results[0].stdout // ""' | jq -c 'select(.type == "system" and .subtype == "init")' | head -1)" ||
        fail "claude-code: its stdout is not stream-json (jq's error above) — check that --events still selects --output-format stream-json"
      [ -n "$init" ] || {
        oh_dump
        fail "claude-code printed no system/init line to read the loaded tools from — check that --events still selects --output-format stream-json --verbose"
      }
      printf '%s' "$init" | jq -e '(.tools | sort) == ["Bash", "Read"] and (.mcp_servers // []) == []
          and (.skills // []) == [] and (.slash_commands // []) == []' >/dev/null || {
        note "  init: $(printf '%s' "$init" | jq -c '{tools, mcp_servers, skills, slash_commands}')"
        fail "claude-code loaded more than the lean set asks for — check the tool_set, load_skills and load_mcp entries in $table"
      }
      ;;
    codex)
      printf '%s' "$OH_REPORT" | jq -e '[.results[0].diagnostics // [] | .[].setting] == ["tool_set"]' >/dev/null || {
        note "  diagnostics: $(oh_field '.results[0].diagnostics' | jq -c .)"
        fail "codex: the lean turn must report tool_set alone as applied in part — check the tool_set, load_skills and load_mcp entries in $table"
      }
      ;;
  esac

  # 2. A threshold below the session's size starts the harness's compaction;
  # turn 1 (no threshold) must not have, so the compaction is the threshold's.
  local early="compacted during the first turn already, so a compaction cannot be attributed to the threshold — rerun the phase; if it recurs, the harness's default threshold fell below this tiny session"
  case "$id" in
    claude-code)
      compacts="$(_oh_claude_compacting)" || exit 1
      [ "$compacts" = false ] || fail "claude-code $early"
      oh_run "$id" "Reply with: ok." "${at[@]}" --auto-compact-tokens 1000 --events
      _oh_lean_turn_ok "$id" auto-compact
      compacts="$(_oh_claude_compacting)" || exit 1
      [ "$compacts" = true ] || {
        oh_dump
        fail "claude-code did not start compacting below the requested size — check the auto_compact_tokens entry (CLAUDE_CODE_AUTO_COMPACT_WINDOW) in $table"
      }
      ;;
    codex)
      rollout="$(_oh_codex_rollout "$(oh_field '.results[0].session_id // ""')")" || exit 1
      before="$(_oh_codex_compactions "$rollout")" || exit 1
      [ "$before" -eq 0 ] || fail "codex $early"
      oh_run "$id" "Reply with: ok." "${at[@]}" --auto-compact-tokens 1000
      _oh_lean_turn_ok "$id" auto-compact
      compacts="$(_oh_codex_compactions "$rollout")" || exit 1
      [ "$compacts" -ge 1 ] || {
        oh_dump
        fail "codex wrote no compacted record below the requested size — check the auto_compact_tokens entry (model_auto_compact_token_limit) in $table"
      }
      ;;
  esac

  bin="$(oh_bin)"
  _oh_phase
  _oh_expect "$id" app-server
  local model_args=()
  [ -n "${OH_MODEL:-}" ] && model_args+=(--model "$OH_MODEL")
  # Inside the sandbox the caller removes, so a failed compaction leaves nothing.
  errf="$dir/compact.stderr"
  report="$(ONEHARNESS_NO_CONFIG=1 "$bin" compact --harness "$id" "${at[@]}" --timeout "${OH_TIMEOUT:-120}" \
    --format json "${model_args[@]+"${model_args[@]}"}" 2>"$errf")" && rc=0 || rc=$?
  if [ "$(printf '%s' "$report" | jq -r '.status // ""' 2>/dev/null)" != completed ]; then
    note "  compact exited $rc: ${report:-<no stdout>}"
    sed 's/^/    /' "$errf" >&2 || note "  could not read its stderr from $errf — check its permissions with ls -la"
    fail "$id: oneharness compact did not complete — read its outcome and stderr above, then check the compact-now entry in $table"
  fi

  oh_run "$id" "What code word did I ask you to remember? Reply with only the code word." "${at[@]}" "${events[@]+"${events[@]}"}"
  _oh_lean_turn_ok "$id" recall
  case "$(oh_field '(.results[0].text // "") + (.results[0].stdout // "")')" in *"$word"*) ;; *)
    oh_dump
    fail "$id: after compaction the session no longer recalls the code word ${word} — check the compact-now entry in $table"
    ;;
  esac
  _oh_lean_context "$id" "$bin" "$dir" "${at[@]}"
  note "PASS: $id lean session (tool set, skills, MCP, image, calls, auto-compact, compact, session context)"
}

# `oneharness session context` over the session the last turn continued must
# answer `resumable` with that turn's token, and a `context_tokens` equal to
# the turn's last call as the report shows it: claude-code's input plus cache
# figures (read from stream-json, not the transcript the verb reads); codex's
# `input_tokens`, which already counts its cached ones.
#   $1 harness id, $2 oneharness binary, $3 scratch directory, $4… the
#   session's --session/--session-dir/--cwd arguments
_oh_lean_context() {
  local id="$1" bin="$2" dir="$3" errf answer rc token want got=""
  shift 3
  local reader="domain::context's reader of $id's stored conversation (crates/oneharness-core/src/domain/context.rs, crates/oneharness-core/src/io/context.rs)"
  errf="$dir/context.stderr"
  answer="$(ONEHARNESS_NO_CONFIG=1 "$bin" session context "$@" --format json 2>"$errf")" && rc=0 || rc=$?
  token="$(oh_field '.results[0].session_id // ""')"
  case "$id" in
    claude-code) want="$(oh_field '(.results[0].calls // [])[-1] // {} | if .input_tokens then .input_tokens + (.cache_read_tokens // 0) + (.cache_write_tokens // 0) else "" end')" ;;
    *) want="$(oh_field '(.results[0].calls // [])[-1].input_tokens // ""')" ;;
  esac
  [ -n "$want" ] || {
    oh_dump
    fail "$id: the recall turn reported no last call's input figure to hold session context to — compare the harness stdout above with the calls entry in the $id row of domain::lean's translation table"
  }
  if [ "$rc" -eq 0 ]; then
    got="$(printf '%s' "$answer" | jq -r --arg token "$token" \
      'if .status == "resumable" and .token == $token then (.context_tokens // "null" | tostring) else "unresumable" end' 2>"$dir/context.jq")" ||
      got="unparsed: $(cat "$dir/context.jq" 2>/dev/null || printf 'jq failed and its error could not be read')"
    [ "$got" = "$want" ] && return
    note "  read: $got"
  fi
  note "  session context exited $rc: ${answer:-<no stdout>}"
  sed 's/^/    /' "$errf" >&2 || note "  could not read its stderr from $errf — check its permissions with ls -la"
  note "  want: resumable, token $token, context_tokens $want (the recall turn's last call)"
  fail "$id: session context did not read the conversation the harness stored as the report did — check $reader against the harness's store"
}
