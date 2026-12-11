#!/usr/bin/env bash
# Hermetic installer e2e: package a just-built oneharness binary into the same
# archive/checksum shape release.yml publishes, then install it through
# scripts/install.sh from a local release directory.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# install.sh's host overrides: every install here but the posed ones in
# verify_platform_selection must detect the real host.
unset ONEHARNESS_HOST_OS ONEHARNESS_HOST_ARCH

say() { printf '%s\n' "$*" >&2; }
fail() {
  printf 'install-e2e: FAIL: %s\n' "$*" >&2
  exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
  cat >&2 <<EOF
Usage: install-e2e.sh <oneharness-bin> <install-dir>

Packages <oneharness-bin> as a local release asset and invokes scripts/install.sh
to install it into <install-dir>.
EOF
}

exe_path() {
  if [ -x "$1" ]; then
    printf '%s' "$1"
    return 0
  fi
  if [ -x "$1.exe" ]; then
    printf '%s' "$1.exe"
    return 0
  fi
  return 1
}

detect_target() {
  local os arch os_part arch_part
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Linux)
      os_part="unknown-linux-gnu"
      EXT="tar.gz"
      BIN_FILE="oneharness"
      ;;
    Darwin)
      os_part="apple-darwin"
      EXT="tar.gz"
      BIN_FILE="oneharness"
      ;;
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
      os_part="pc-windows-msvc"
      EXT="zip"
      BIN_FILE="oneharness.exe"
      ;;
    *) fail "unsupported operating system: $os" ;;
  esac

  case "$arch" in
    x86_64 | amd64) arch_part="x86_64" ;;
    arm64 | aarch64) arch_part="aarch64" ;;
    *) fail "unsupported architecture: $arch" ;;
  esac
  [ "$os_part:$arch_part" != "apple-darwin:x86_64" ] ||
    fail "Intel macOS is no longer released; run this on an Apple Silicon Mac or another platform release-platforms.toml declares"

  # The same correction install.sh makes for a shell emulating x64 on a
  # Windows ARM64 host, so the archive staged here is the one it will ask for.
  if [ "$EXT" = "zip" ] && [ "$arch_part" = "x86_64" ]; then
    case "${PROCESSOR_ARCHITECTURE:-}:${PROCESSOR_IDENTIFIER:-}" in
      ARM64:* | *:ARMv8* | *:ARM64*) arch_part="aarch64" ;;
    esac
  fi

  TARGET="${arch_part}-${os_part}"
}

sha256_of() {
  local f="$1"
  if have sha256sum; then
    sha256sum "$f" | awk '{print $1}'
  elif have shasum; then
    shasum -a 256 "$f" | awk '{print $1}'
  elif have openssl; then
    openssl dgst -sha256 "$f" | awk '{print $NF}'
  else
    fail "no SHA-256 tool found"
  fi
}

make_archive() {
  local stage="$1" archive="$2"
  case "$archive" in
    *.tar.gz)
      tar -czf "$archive" -C "$stage" "$BIN_FILE"
      ;;
    *.zip)
      if have zip; then
        (cd "$stage" && zip -q "$archive" "$BIN_FILE")
      elif have powershell.exe && have cygpath; then
        local win_bin win_archive
        win_bin="$(cygpath -w "$stage/$BIN_FILE")"
        win_archive="$(cygpath -w "$archive")"
        powershell.exe -NoProfile -Command \
          "Compress-Archive -LiteralPath '$win_bin' -DestinationPath '$win_archive' -Force"
      elif have python3; then
        python3 -c 'import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z: z.write(sys.argv[2], sys.argv[3])' \
          "$archive" "$stage/$BIN_FILE" "$BIN_FILE"
      else
        fail "need zip, PowerShell Compress-Archive or python3 to create $archive"
      fi
      ;;
    *) fail "unknown archive type: $archive" ;;
  esac
}

if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
  usage
  exit 0
fi

[ "$#" -eq 2 ] || {
  usage
  exit 2
}

source_bin="$(exe_path "$1")" || fail "binary not found or not executable: $1"
install_dir="$2"
version="${ONEHARNESS_INSTALL_E2E_VERSION:-v0.0.0-e2e}"

detect_target

work="$(mktemp -d 2>/dev/null || mktemp -d -t oneharness-install-e2e)" ||
  fail "could not create temporary directory"
trap 'rm -rf "$work"' EXIT INT TERM

release_dir="$work/release"
stage="$work/stage"
# The mirror mirrors GitHub's <base>/<tag>/<asset> layout, so the archive lives
# under a version subdirectory just as install.sh (and a real mirror) expects.
mkdir -p "$release_dir/$version" "$stage"
cp "$source_bin" "$stage/$BIN_FILE"
chmod 0755 "$stage/$BIN_FILE"

archive="oneharness-${version}-${TARGET}.${EXT}"
sumfile="oneharness-${version}-${TARGET}.sha256"
bundlefile="oneharness-${version}-${TARGET}.sigstore.json"
archive_path="$release_dir/$version/$archive"

make_archive "$stage" "$archive_path"
good_sum="$(sha256_of "$archive_path")"

# An independent checksum trust root (a separate directory from the archive
# mirror), so a valid checksum vouches for the archive without any verifier or
# network — the sum_trusted=yes path.
trust_dir="$work/trust"
mkdir -p "$trust_dir/$version"
printf '%s  %s\n' "$good_sum" "$archive" >"$trust_dir/$version/$sumfile"

# place_sum <dir> — write the good checksum into <dir>/<version>/ so tests can
# stand up their own trust roots.
place_sum() {
  mkdir -p "$1/$version"
  printf '%s  %s\n' "$good_sum" "$archive" >"$1/$version/$sumfile"
}

say "install-e2e: installing oneharness from local mirror ${archive}"
# Archive from the local mirror; checksum from a SEPARATE local trust root, so
# the install verifies hermetically (no verifier, no network) via a checksum the
# mirror does not control.
ONEHARNESS_RELEASE_BASE_URL="$release_dir" \
  ONEHARNESS_CHECKSUM_BASE_URL="$trust_dir" \
  sh "$repo_root/scripts/install.sh" --version "$version" --to "$install_dir" >&2

installed="$(exe_path "$install_dir/oneharness")" ||
  fail "installer did not create oneharness under $install_dir"
"$installed" --version >&2

# Prove the checksum trust root is independent of the archive mirror: an archive
# is accepted only against a checksum from a *separate* source, a tampered mirror
# archive is rejected, and a checksum that shares the mirror's origin is refused
# outright (it is no trust root at all).
verify_trust_root_independence() {
  local mirror probe
  mirror="$work/mirror"
  probe="$work/probe"
  mkdir -p "$mirror/$version" "$probe"
  cp "$archive_path" "$mirror/$version/$archive"

  # (1) Good archive from the mirror + checksum from the independent root installs.
  if ! ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust_dir" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe/ok" >/dev/null 2>&1; then
    fail "independent trust root rejected a valid archive"
  fi
  exe_path "$probe/ok/oneharness" >/dev/null ||
    fail "trust-root install produced no binary"

  # (2) Tamper the mirror's archive; the trusted checksum is unchanged -> must fail.
  printf 'tampered\n' >>"$mirror/$version/$archive"
  if ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust_dir" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe/bad" >/dev/null 2>&1; then
    fail "installer accepted a tampered mirror archive against an independent checksum"
  fi

  # (3) A checksum that shares the mirror's origin is refused, not trusted:
  #     restore the good archive, put the checksum in the *same* mirror dir, and
  #     ship no attestation bundle. With nothing independent to vouch for it,
  #     the install must abort rather than trust the mirror's own checksum.
  cp "$archive_path" "$mirror/$version/$archive"
  place_sum "$mirror"
  if ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$mirror" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe/self" >/dev/null 2>&1; then
    fail "installer trusted a checksum sharing the mirror's origin"
  fi
  say "install-e2e: trust-root independence verified (tampered + mirror-origin checksums rejected)"
}

# Prove install.sh runs a Sigstore verifier and gates on its verdict. A real
# offline verification needs a genuine signed bundle, so stub every verifier
# (cosign/sigstore/gh) on PATH: the stub records the call and passes or fails on
# demand. The checksum here shares the mirror's origin (refused), so the Sigstore
# attestation is the ONLY thing that can authorize the install — isolating the
# gate. Pass -> installs; fail -> aborts.
# llmlint: ignore-block[e2e_not_mocked] A real verifier needs a genuine bundle
# signed by the release's OIDC identity, which exists only once a release is cut;
# that real boundary is driven by release.yml's verify-attestation job (real
# cosign and sigstore-python over the published bundle). This offline e2e owns
# only install.sh's gating on the verdict, so the verifier is the one stubbed seam.
verify_attestation_gate() {
  local mirror probe stubdir log tool
  mirror="$work/att-mirror"
  probe="$work/att-probe"
  stubdir="$work/stub"
  mkdir -p "$mirror/$version" "$probe" "$stubdir"

  cp "$archive_path" "$mirror/$version/$archive"
  place_sum "$mirror"                         # mirror-origin -> refused
  printf '{}' >"$mirror/$version/$bundlefile" # placeholder; stub judges it

  for tool in cosign sigstore gh; do
    cat >"$stubdir/$tool" <<STUB
#!/bin/sh
echo "$tool \$*" >> "\$STUB_LOG"
exit "\${STUB_EXIT:-0}"
STUB
    chmod +x "$stubdir/$tool"
  done
  log="$work/verifier-calls.log"
  : >"$log"

  # (1) Verifier passes -> install succeeds AND a verifier actually ran.
  if ! PATH="$stubdir:$PATH" STUB_LOG="$log" STUB_EXIT=0 \
    ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$mirror" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe/ok" >/dev/null 2>&1; then
    fail "install rejected an archive whose Sigstore attestation verified"
  fi
  grep -q "verify" "$log" || fail "install did not invoke a Sigstore verifier"

  # (2) Verifier fails -> no independent root remains -> install must abort.
  if PATH="$stubdir:$PATH" STUB_LOG="$log" STUB_EXIT=1 \
    ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$mirror" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe/bad" >/dev/null 2>&1; then
    fail "installer accepted an archive whose Sigstore attestation failed"
  fi
  say "install-e2e: Sigstore attestation gate verified (a verifier runs; a failed attestation aborts)"
}
# llmlint: ignore-end[e2e_not_mocked]

# Prove install.sh picks the right artifact for every host it supports, not
# only for the one this runs on. Each host is posed through the inputs install.sh
# documents for it — ONEHARNESS_HOST_OS / ONEHARNESS_HOST_ARCH, plus the
# PROCESSOR_* variables Windows sets — and the release source substituted at
# ONEHARNESS_RELEASE_BASE_URL, which serves an archive for EVERY platform
# release-platforms.toml declares, each carrying a binary that names its own
# target. So a host mapped to the wrong platform installs a binary naming the
# wrong target, and one mapped to an unpublished platform fails its download.
# The last case poses nothing: this runner's own detection, unaltered, must pick
# the platform it really is.
verify_platform_selection() {
  local mirror trust probe declared target ext bin_file name expected
  local host_os host_arch proc_arch proc_id want installed label
  mirror="$work/platform-mirror"
  trust="$work/platform-trust"
  mkdir -p "$mirror/$version" "$trust/$version"

  declared="$(awk '
        /^\[\[platform\]\]$/ { if (t != "") print t, a; t = ""; a = ""; next }
        /^target = "/ { t = $3; gsub(/"/, "", t) }
        /^archive = "/ { a = $3; gsub(/"/, "", a) }
        END { if (t != "") print t, a }
    ' "$repo_root/release-platforms.toml")"
  [ -n "$declared" ] || fail "release-platforms.toml declares no platform to stage; restore its [[platform]] entries (bash scripts/check-release-targets.sh names what is wrong with it)"

  while read -r target ext; do
    case "$target" in
      *-windows-*) bin_file="oneharness.exe" ;;
      *) bin_file="oneharness" ;;
    esac
    rm -rf "$work/platform-stage"
    mkdir -p "$work/platform-stage"
    printf 'oneharness fixture for %s\n' "$target" >"$work/platform-stage/$bin_file"
    name="oneharness-${version}-${target}"
    BIN_FILE="$bin_file" make_archive "$work/platform-stage" "$mirror/$version/${name}.${ext}"
    printf '%s  %s\n' "$(sha256_of "$mirror/$version/${name}.${ext}")" "${name}.${ext}" \
      >"$trust/$version/${name}.sha256"
  done <<<"$declared"

  # ONEHARNESS_HOST_OS | ONEHARNESS_HOST_ARCH | PROCESSOR_ARCHITECTURE |
  # PROCESSOR_IDENTIFIER | target. Every posed case sets both PROCESSOR_*
  # variables, so the runner's own (a Windows job has them) can never decide
  # one. The final row, `host`, poses nothing and expects this runner's own
  # platform as detect_target above reads it.
  while IFS='|' read -r host_os host_arch proc_arch proc_id want; do
    if [ "$host_os" = "host" ]; then
      label="this runner (unposed)"
      probe="$work/platform-probe/host"
      rm -rf "$probe"
      if ! ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust" \
        sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe" \
        >"$work/platform.out" 2>&1; then
        cat "$work/platform.out" >&2
        fail "install.sh refused $label; it should have installed $want — fix detect_target in scripts/install.sh, whose refusal is printed above"
      fi
    else
      label="a $host_os $host_arch host (PROCESSOR_ARCHITECTURE='$proc_arch', PROCESSOR_IDENTIFIER='$proc_id')"
      probe="$work/platform-probe/$want-$host_arch"
      rm -rf "$probe"
      if ! ONEHARNESS_HOST_OS="$host_os" ONEHARNESS_HOST_ARCH="$host_arch" \
        PROCESSOR_ARCHITECTURE="$proc_arch" PROCESSOR_IDENTIFIER="$proc_id" \
        ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust" \
        sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe" \
        >"$work/platform.out" 2>&1; then
        cat "$work/platform.out" >&2
        fail "install.sh refused $label; it should have installed $want — fix detect_target in scripts/install.sh, whose refusal is printed above"
      fi
    fi
    case "$want" in
      *-windows-*) bin_file="oneharness.exe" ;;
      *) bin_file="oneharness" ;;
    esac
    [ -f "$probe/$bin_file" ] ||
      fail "install.sh on $label installed no $bin_file under $probe (found: $(ls "$probe" 2>/dev/null)); check the binary name detect_target in scripts/install.sh picks for $want"
    expected="oneharness fixture for $want"
    installed="$(cat "$probe/$bin_file")"
    [ "$installed" = "$expected" ] ||
      fail "install.sh on $label installed the artifact saying '$installed'; it should have installed $want — fix the target detect_target in scripts/install.sh maps this host to"
  done <<CASES
Linux|x86_64|||x86_64-unknown-linux-gnu
Linux|aarch64|||aarch64-unknown-linux-gnu
Darwin|arm64|||aarch64-apple-darwin
MINGW64_NT-10.0-26100|x86_64|AMD64|Intel64 Family 6 Model 85 Stepping 7, GenuineIntel|x86_64-pc-windows-msvc
MINGW64_NT-10.0-26100|aarch64|ARM64|ARMv8 (64-bit) Family 8 Model 1 Revision 201, Qualcomm Technologies Inc|aarch64-pc-windows-msvc
MINGW64_NT-10.0-26100|x86_64|AMD64|ARMv8 (64-bit) Family 8 Model 1 Revision 201, Qualcomm Technologies Inc|aarch64-pc-windows-msvc
MINGW64_NT-10.0-26100|x86_64|ARM64|ARMv8 (64-bit) Family 8 Model 1 Revision 201, Qualcomm Technologies Inc|aarch64-pc-windows-msvc
MSYS_NT-10.0-26100|x86_64|AMD64|ARM64 Family 8 Model 1 Revision 201, Qualcomm Technologies Inc|aarch64-pc-windows-msvc
host||||$TARGET
CASES

  # llmlint: ignore-block[tests_mirror_real_usage, e2e_not_mocked] No runner is
  # an Intel Mac, and none is a Rosetta shell on demand. The Intel case poses
  # install.sh's documented ONEHARNESS_HOST_OS/ARCH inputs, as every case above
  # does; the Rosetta cases stub only uname -m and sysctl hw.optional.arm64, the
  # kernel facts install.sh reads. Download, checksum and extraction run for real.
  # Intel macOS is discontinued. Serve a decoy archive for it anyway, so an
  # installer that still mapped an Intel Mac would install it and pass; the
  # refusal must come from install.sh itself, by name, before any download.
  rm -rf "$work/platform-stage"
  mkdir -p "$work/platform-stage"
  printf 'oneharness fixture for x86_64-apple-darwin\n' >"$work/platform-stage/oneharness"
  name="oneharness-${version}-x86_64-apple-darwin"
  BIN_FILE=oneharness make_archive "$work/platform-stage" "$mirror/$version/${name}.tar.gz"
  printf '%s  %s\n' "$(sha256_of "$mirror/$version/${name}.tar.gz")" "${name}.tar.gz" \
    >"$trust/$version/${name}.sha256"
  probe="$work/platform-probe/intel-mac"
  rm -rf "$probe"
  if ONEHARNESS_HOST_OS=Darwin ONEHARNESS_HOST_ARCH=x86_64 \
    PROCESSOR_ARCHITECTURE="" PROCESSOR_IDENTIFIER="" \
    ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust" \
    sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe" \
    >"$work/platform.out" 2>&1; then
    cat "$work/platform.out" >&2
    fail "install.sh installed on an Intel Mac; it must refuse, saying Intel macOS is no longer supported — fix detect_target in scripts/install.sh"
  fi
  grep -qF "Intel macOS is no longer supported" "$work/platform.out" || {
    cat "$work/platform.out" >&2
    fail "install.sh refused an Intel Mac without saying Intel macOS is no longer supported (its output is above) — fix detect_target in scripts/install.sh"
  }
  [ ! -e "$probe/oneharness" ] ||
    fail "install.sh left a binary at $probe while refusing an Intel Mac"

  # An unposed Mac whose shell reports x86_64: only the kernel's arm64 answer
  # tells a Rosetta shell on Apple Silicon from an Intel Mac. uname and sysctl
  # are the host boundary, so each case stubs them on PATH and poses nothing
  # else. sysctl answering 1 installs the native arm64 build; 0, or a failed
  # probe (an Intel kernel has no such key), refuses by name.
  local stubs answer rc
  stubs="$work/platform-stubs"
  mkdir -p "$stubs"
  cat >"$stubs/uname" <<'STUB'
#!/bin/sh
case "$1" in -m) echo x86_64 ;; *) echo Darwin ;; esac
STUB
  chmod +x "$stubs/uname"
  for answer in 1 0 fail; do
    if [ "$answer" = fail ]; then
      cat >"$stubs/sysctl" <<'STUB'
#!/bin/sh
echo "sysctl: unknown oid hw.optional.arm64" >&2
exit 1
STUB
    else
      printf '#!/bin/sh\necho %s\n' "$answer" >"$stubs/sysctl"
    fi
    chmod +x "$stubs/sysctl"
    probe="$work/platform-probe/rosetta-$answer"
    rm -rf "$probe"
    set +e
    PATH="$stubs:$PATH" PROCESSOR_ARCHITECTURE="" PROCESSOR_IDENTIFIER="" \
      ONEHARNESS_RELEASE_BASE_URL="$mirror" ONEHARNESS_CHECKSUM_BASE_URL="$trust" \
      sh "$repo_root/scripts/install.sh" --version "$version" --to "$probe" \
      >"$work/platform.out" 2>&1
    rc=$?
    set -e
    if [ "$answer" = 1 ]; then
      [ "$rc" -eq 0 ] || {
        cat "$work/platform.out" >&2
        fail "install.sh refused a Rosetta shell on Apple Silicon (sysctl hw.optional.arm64 = 1); it should install aarch64-apple-darwin — fix detect_target in scripts/install.sh"
      }
      installed="$(cat "$probe/oneharness")"
      [ "$installed" = "oneharness fixture for aarch64-apple-darwin" ] ||
        fail "install.sh under Rosetta on Apple Silicon installed '$installed'; it should install aarch64-apple-darwin — fix detect_target in scripts/install.sh"
    else
      if [ "$rc" -eq 0 ] || ! grep -qF "Intel macOS is no longer supported" "$work/platform.out"; then
        cat "$work/platform.out" >&2
        fail "install.sh on an x86_64 Mac whose arm64 probe answered '$answer' exited $rc without refusing Intel macOS by name — fix detect_target in scripts/install.sh"
      fi
    fi
  done
  # llmlint: ignore-end[tests_mirror_real_usage, e2e_not_mocked]
}

# Prove install.sh's .zip extraction fails loudly, with a next action, when
# unzip fails or its fallback cannot run. Each case poses a Windows host and serves the
# platform mirror's x86_64 Windows zip on a PATH with no unzip: every PATH
# directory holding one is shadowed by a directory of links to everything else
# in it. A Windows runner has no unzip to hide, and its smoke drives the real
# Expand-Archive success path above, so the cases run on Linux and macOS only.
# llmlint: ignore-block[e2e_not_mocked] Hiding a real unzip and posing a missing
# or failing PowerShell are the only ways to reach these refusals off Windows;
# the real Expand-Archive path is the Windows runner's install above.
verify_zip_extraction_failures() {
  case "$(uname -s)" in MINGW* | MSYS* | CYGWIN* | Windows_NT) return 0 ;; esac
  local shadow_path dir entry n stubs case_name case_path cyg_mode want ps_runs rc out
  local -a path_dirs
  shadow_path=""
  n=0
  IFS=: read -r -a path_dirs <<<"$PATH"
  for dir in "${path_dirs[@]}"; do
    if [ -n "$dir" ] && [ -e "$dir/unzip" ]; then
      n=$((n + 1))
      mkdir -p "$work/zip-shadow/$n" ||
        fail "could not create the PATH shadow $work/zip-shadow/$n; check that the temp dir is writable"
      for entry in "$dir"/*; do
        [ "$(basename "$entry")" != unzip ] || continue
        ln -s "$entry" "$work/zip-shadow/$n/" ||
          fail "could not link $entry into the PATH shadow; check that the temp dir is writable and supports symlinks"
      done
      dir="$work/zip-shadow/$n"
    fi
    shadow_path="${shadow_path:+$shadow_path:}$dir"
  done
  stubs="$work/zip-stubs"
  out="$work/zip.out"
  # One cygpath stand-in serves every case: CYGPATH_STUB picks which of the
  # archive (*.zip) or destination (*unpack) conversions fails or comes back
  # empty; any other conversion echoes its path.
  mkdir -p "$stubs" ||
    fail "could not create the stand-in directory $stubs; check that the temp dir is writable"
  cat >"$stubs/cygpath" <<'STUB' || fail "could not write the cygpath stand-in $stubs/cygpath; check that the temp dir is writable"
#!/bin/sh
case "${CYGPATH_STUB:-}:$2" in
  fail-zip:*.zip | fail-dest:*unpack)
    echo "cygpath: stub refused" >&2
    exit 1
    ;;
  empty-zip:*.zip | empty-dest:*unpack) exit 0 ;;
esac
printf '%s\n' "$2"
STUB
  cat >"$stubs/powershell.exe" <<STUB || fail "could not write the PowerShell stand-in $stubs/powershell.exe; check that the temp dir is writable"
#!/bin/sh
echo ran >"$work/zip-ps-ran"
echo "Expand-Archive: stub refused" >&2
exit 1
STUB
  mkdir -p "$work/zip-bad-unzip" ||
    fail "could not create the stand-in directory $work/zip-bad-unzip; check that the temp dir is writable"
  cat >"$work/zip-bad-unzip/unzip" <<'STUB' || fail "could not write the unzip stand-in $work/zip-bad-unzip/unzip; check that the temp dir is writable"
#!/bin/sh
echo "unzip: stub refused" >&2
exit 1
STUB
  chmod +x "$stubs/cygpath" "$stubs/powershell.exe" "$work/zip-bad-unzip/unzip" ||
    fail "could not mark the cygpath/PowerShell/unzip stand-ins executable; check that the temp dir is not mounted noexec"
  PATH="$shadow_path" command -v unzip >/dev/null 2>&1 &&
    fail "could not hide unzip from install.sh (still at $(PATH="$shadow_path" command -v unzip)); fix the PATH shadowing in verify_zip_extraction_failures"

  # case | stand-ins on PATH | CYGPATH_STUB | diagnostic | PowerShell must run
  # Single quotes in a diagnostic stay paired, as in 'unzip': notignored reads
  # a lone one in this heredoc as an open string and loses the ignore-end below.
  while IFS='|' read -r case_name case_path cyg_mode want ps_runs; do
    rm -rf "$work/zip-probe" "$work/zip-ps-ran" ||
      fail "could not clear the previous case's output under $work; check its permissions"
    set +e
    PATH="$case_path" CYGPATH_STUB="$cyg_mode" \
      ONEHARNESS_HOST_OS="MINGW64_NT-10.0-26100" \
      ONEHARNESS_HOST_ARCH=x86_64 PROCESSOR_ARCHITECTURE=AMD64 \
      PROCESSOR_IDENTIFIER="Intel64 Family 6 Model 85 Stepping 7, GenuineIntel" \
      ONEHARNESS_RELEASE_BASE_URL="$work/platform-mirror" \
      ONEHARNESS_CHECKSUM_BASE_URL="$work/platform-trust" \
      sh "$repo_root/scripts/install.sh" --version "$version" --to "$work/zip-probe" \
      >"$out" 2>&1
    rc=$?
    set -e
    if [ "$rc" -eq 0 ] || ! grep -qF "$want" "$out" || ! grep -qF "re-run" "$out"; then
      cat "$out" >&2
      fail "install.sh zip extraction case $case_name exited $rc without the '$want … re-run' diagnostic — fix extract() in scripts/install.sh"
    fi
    [ ! -e "$work/zip-probe/oneharness.exe" ] ||
      fail "install.sh installed a binary although extraction failed ($case_name); make extract() in scripts/install.sh abort on that failure"
    if [ "$ps_runs" = yes ]; then
      [ -e "$work/zip-ps-ran" ] ||
        fail "install.sh never ran PowerShell ($case_name); its Expand-Archive fallback should have been tried"
    else
      [ ! -e "$work/zip-ps-ran" ] ||
        fail "install.sh ran PowerShell after a failed cygpath conversion ($case_name); it must stop at the conversion"
    fi
  done <<CASES
no-tools|$shadow_path||need 'unzip' (or PowerShell|no
unzip-fails|$work/zip-bad-unzip:$stubs:$shadow_path|ok|unzip failed to extract|no
powershell-fails|$stubs:$shadow_path|ok|PowerShell Expand-Archive failed to extract|yes
archive-cygpath-fails|$stubs:$shadow_path|fail-zip|.zip to a Windows path|no
archive-cygpath-empty|$stubs:$shadow_path|empty-zip|.zip to a Windows path|no
dest-cygpath-fails|$stubs:$shadow_path|fail-dest|unpack to a Windows path|no
dest-cygpath-empty|$stubs:$shadow_path|empty-dest|unpack to a Windows path|no
CASES
}
# llmlint: ignore-end[e2e_not_mocked]

verify_trust_root_independence
verify_attestation_gate
verify_platform_selection
verify_zip_extraction_failures
say "install-e2e: ok"
