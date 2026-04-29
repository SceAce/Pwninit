#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
PWNINIT_BIN="$ROOT/bin/pwninit"

PASS_COUNT=0
SKIP_COUNT=0

log() { printf '[*] %s\n' "$*"; }
ok() { printf '[+] %s\n' "$*"; PASS_COUNT=$((PASS_COUNT + 1)); }
skip() { printf '[~] %s\n' "$*"; SKIP_COUNT=$((SKIP_COUNT + 1)); }
fail() {
  printf '[-] %s\n' "$*" >&2
  exit 1
}

run_pwninit() {
  "$PWNINIT_BIN" "$@"
}

run_libc() {
  local bin="$1"
  shift
  "$PWNINIT_BIN" --skip-venv-check --skip-checksec --skip-exp --only-libc "$bin" "$@"
}

require_cmd() {
  local c
  for c in "$@"; do
    command -v "$c" >/dev/null 2>&1 || fail "missing command: $c"
  done
}

python_cmd() {
  if command -v python3 >/dev/null 2>&1; then
    printf '%s\n' "python3"
  elif command -v python >/dev/null 2>&1; then
    printf '%s\n' "python"
  else
    fail "missing command: python3 or python"
  fi
}

assert_eq() {
  local expected="$1"
  local actual="$2"
  local msg="$3"
  [[ "$expected" == "$actual" ]] || fail "$msg (expected='$expected', actual='$actual')"
}

assert_file_exists() {
  local path="$1"
  local msg="$2"
  [[ -e "$path" ]] || fail "$msg (missing '$path')"
}

assert_contains() {
  local haystack="$1"
  local needle="$2"
  local msg="$3"
  grep -Fq -- "$needle" <<<"$haystack" || fail "$msg (missing '$needle')"
}

assert_symlink_target() {
  local path="$1"
  local expected="$2"
  local msg="$3"
  local actual

  [[ -L "$path" ]] || fail "$msg (not a symlink: '$path')"
  actual="$(readlink -- "$path")"
  [[ "$actual" == "$expected" ]] || fail "$msg (expected='$expected', actual='$actual')"
}

assert_glob_exists() {
  local pattern="$1"
  local msg="$2"
  compgen -G "$pattern" >/dev/null || fail "$msg (missing '$pattern')"
}

clibc_test_sha256() {
  sha256sum -- "$1" | awk '{print $1}'
}

detect_host_libs() {
  local out
  out="$(ldd /bin/true 2>/dev/null || true)"

  HOST_LIBC="$(printf '%s\n' "$out" | awk '/libc\.so\.6 =>/ { print $3; exit }')"
  HOST_LD="$(printf '%s\n' "$out" | awk '/ld-linux/ { for (i = 1; i <= NF; i++) if ($i ~ /^\//) { print $i; exit } }')"

  if [[ -z "${HOST_LD:-}" ]]; then
    HOST_LD="$(patchelf --print-interpreter /bin/true 2>/dev/null || true)"
  fi

  [[ -n "${HOST_LIBC:-}" ]] || fail "could not detect host libc from ldd /bin/true"
  [[ -n "${HOST_LD:-}" ]] || fail "could not detect host ld from ldd/patchelf"
  assert_file_exists "$HOST_LIBC" "detected host libc is invalid"
  assert_file_exists "$HOST_LD" "detected host ld is invalid"
  HOST_GLIBC_SERIES="$(
    strings -a -- "$HOST_LIBC" 2>/dev/null |
      grep -Eo 'GLIBC_[0-9]+\.[0-9]+' |
      sed 's/^GLIBC_//' |
      sort -V |
      tail -n 1
  )"
  [[ -n "${HOST_GLIBC_SERIES:-}" ]] || fail "could not detect host glibc series"
}

detect_binary_arch() {
  local info
  info="$(file -b -- /bin/true)"
  if [[ "$info" == *"ELF 32-bit"* ]]; then
    AIO_ARCH_DIR="i386"
    AIO_DEFAULT_LD="ld-linux.so.2"
  elif [[ "$info" == *"ELF 64-bit"* ]]; then
    AIO_ARCH_DIR="amd64"
    AIO_DEFAULT_LD="ld-linux-x86-64.so.2"
  else
    fail "unsupported host arch for test: $info"
  fi
}

test_two_mode() {
  local case_dir="$WORK_DIR/l_mode"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_l"

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"

  ln -s -- "$HOST_LD" "$src_dir/custom-ld.so"
  ln -s -- "$HOST_LIBC" "$src_dir/custom-libc.so"

  run_libc "$bin" -W "$src_dir/custom-ld.so" "$src_dir/custom-libc.so"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$case_dir/libs/custom-ld.so" "$interp" "L mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "L mode rpath mismatch"
  assert_file_exists "$case_dir/libs/libc.so.6" "L mode libc symlink/file missing"

  "$bin" >/dev/null
  ok "two mode (-W/--two)"
}

test_two_mode_repairs_loader_permission() {
  local case_dir="$WORK_DIR/l_mode_perm"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_l_perm"

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"

  cp -fL -- "$HOST_LD" "$src_dir/ld-noexec.so"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc.so.6"
  chmod 0644 -- "$src_dir/ld-noexec.so"

  run_libc "$bin" -W "$src_dir/ld-noexec.so" "$src_dir/libc.so.6"

  [[ -x "$case_dir/libs/ld-noexec.so" ]] || fail "L mode did not repair interpreter executable permission"
  "$bin" >/dev/null
  ok "two mode repairs loader permission"
}

test_two_mode_autofixes_swapped_order_and_bad_link() {
  local case_dir="$WORK_DIR/l_mode_swapped"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_l_swapped"
  local out

  mkdir -p -- "$src_dir" "$case_dir/libs"
  cp -- /bin/true "$bin"
  cp -fL -- "$HOST_LD" "$src_dir/ld-linux-x86-64.so.2"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc.so.6"

  ln -s -- ld-linux-x86-64.so.2 "$case_dir/libs/libc.so.6"
  out="$(run_libc "$bin" -W "$src_dir/libc.so.6" "$src_dir/ld-linux-x86-64.so.2" 2>&1)"
  assert_contains "$out" "参数顺序疑似写反" "two mode did not warn about swapped ld/libc order"

  local interp rpath libc_real ld_real
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"
  assert_eq "$case_dir/libs/ld-linux-x86-64.so.2" "$interp" "swapped two mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "swapped two mode rpath mismatch"
  [[ ! -L "$case_dir/libs/libc.so.6" ]] || fail "swapped two mode left stale libc.so.6 symlink"

  libc_real="$(clibc_test_sha256 "$case_dir/libs/libc.so.6")"
  ld_real="$(clibc_test_sha256 "$case_dir/libs/ld-linux-x86-64.so.2")"
  assert_eq "$(clibc_test_sha256 "$HOST_LIBC")" "$libc_real" "swapped two mode libc content mismatch"
  assert_eq "$(clibc_test_sha256 "$HOST_LD")" "$ld_real" "swapped two mode ld content mismatch"

  "$bin" >/dev/null
  ok "two mode autofixes swapped order and stale symlink"
}

test_wizard_two_mode() {
  local case_dir="$WORK_DIR/wizard_two"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_wizard"

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"
  cp -fL -- "$HOST_LD" "$src_dir/ld-linux-x86-64.so.2"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc.so.6"

  printf '2\n%s\n%s\nn\n\n' "$src_dir/ld-linux-x86-64.so.2" "$src_dir/libc.so.6" |
    "$PWNINIT_BIN" --wizard --skip-venv-check --skip-checksec --skip-exp "$bin" >/dev/null

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"
  assert_eq "$case_dir/libs/ld-linux-x86-64.so.2" "$interp" "wizard two mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "wizard two mode rpath mismatch"

  "$bin" >/dev/null
  ok "interactive wizard two mode"
}

test_auto_missing_prefers_aio() {
  local case_dir="$WORK_DIR/auto_missing_aio"
  local aio_dir="$case_dir/aio"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_auto_missing"
  local selected="${HOST_GLIBC_SERIES}-test_${AIO_ARCH_DIR}"

  mkdir -p -- "$aio_dir/libs/$selected" "$src_dir"
  cp -- /bin/true "$bin"
  patchelf --add-needed libcustom.so.2 "$bin"

  cp -fL -- "$HOST_LD" "$src_dir/$AIO_DEFAULT_LD"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc-2.36.so"
  cp -fL -- "$HOST_LIBC" "$aio_dir/libs/$selected/libcustom.so.2"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin" -W --auto-missing "$src_dir/$AIO_DEFAULT_LD" "$src_dir/libc-2.36.so"

  assert_file_exists "$case_dir/libs/libcustom.so.2" "auto-missing did not copy dependency from aio"
  ldd "$bin" | grep -Fq "libcustom.so.2 =>" || fail "auto-missing aio dependency was not resolved by ldd"
  ok "auto-missing prefers glibc-all-in-one"
}

test_single_libc_mode_from_aio() {
  local case_dir="$WORK_DIR/single_libc_mode"
  local aio_dir="$case_dir/aio"
  local src_dir="$case_dir/src"
  local bin_flag="$case_dir/true_single_flag"
  local bin_pos="$case_dir/true_single_pos"
  local selected="2.36-test_${AIO_ARCH_DIR}"
  local libc_ref="$src_dir/libc-2.36.so"

  mkdir -p -- "$aio_dir/libs/$selected" "$src_dir"
  cp -- /bin/true "$bin_flag"
  cp -- /bin/true "$bin_pos"
  cp -fL -- "$HOST_LD" "$aio_dir/libs/$selected/$AIO_DEFAULT_LD"
  cp -fL -- "$HOST_LIBC" "$aio_dir/libs/$selected/libc.so.6"
  cp -fL -- "$HOST_LIBC" "$libc_ref"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin_flag" --libc "$libc_ref"
  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin_pos" "$libc_ref"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin_flag")"
  rpath="$(patchelf --print-rpath "$bin_flag")"
  assert_eq "$case_dir/libs/$AIO_DEFAULT_LD" "$interp" "single libc mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "single libc mode rpath mismatch"
  assert_file_exists "$case_dir/libs/libc.so.6" "single libc mode libc.so.6 link missing"

  "$bin_flag" >/dev/null
  "$bin_pos" >/dev/null
  ok "single libc mode from glibc-all-in-one"
}

test_single_libc_mode_selects_candidate() {
  local case_dir="$WORK_DIR/single_libc_select"
  local aio_dir="$case_dir/aio"
  local src_dir="$case_dir/src"
  local bin_index="$case_dir/true_single_index"
  local bin_version="$case_dir/true_single_version"
  local first="${HOST_GLIBC_SERIES}-first_${AIO_ARCH_DIR}"
  local second="${HOST_GLIBC_SERIES}-second_${AIO_ARCH_DIR}"
  local libc_ref="$src_dir/libc.so.6"

  mkdir -p -- "$aio_dir/libs/$first" "$aio_dir/libs/$second" "$src_dir"
  cp -- /bin/true "$bin_index"
  cp -- /bin/true "$bin_version"
  cp -fL -- "$HOST_LD" "$aio_dir/libs/$first/$AIO_DEFAULT_LD"
  cp -fL -- "$HOST_LD" "$aio_dir/libs/$second/ld-second.so"
  cp -fL -- "$HOST_LIBC" "$libc_ref"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin_index" --libc "$libc_ref" --libc-index 2
  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin_version" "$libc_ref" --libc-version second

  local interp_index interp_version
  interp_index="$(patchelf --print-interpreter "$bin_index")"
  interp_version="$(patchelf --print-interpreter "$bin_version")"
  assert_eq "$case_dir/libs/ld-second.so" "$interp_index" "single libc index selection mismatch"
  assert_eq "$case_dir/libs/ld-second.so" "$interp_version" "single libc version selection mismatch"

  "$bin_index" >/dev/null
  "$bin_version" >/dev/null
  ok "single libc mode candidate selection"
}

test_manual_mode() {
  local case_dir="$WORK_DIR/d_mode"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_d"
  local ld_name

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"

  ld_name="$(basename -- "$HOST_LD")"
  ln -s -- "$HOST_LD" "$src_dir/$ld_name"
  ln -s -- "$HOST_LIBC" "$src_dir/libc.so.6"

  run_libc "$bin" --manual "$src_dir"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$case_dir/libs/$ld_name" "$interp" "D mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "D mode rpath mismatch"
  assert_file_exists "$case_dir/libs/libc.so.6" "D mode libc.so.6 missing"

  "$bin" >/dev/null
  ok "manual mode (-M/--manual)"
}

test_manual_mode_nested_libc() {
  local case_dir="$WORK_DIR/d_mode_nested"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_d_nested"

  mkdir -p -- "$src_dir/usr/lib"
  cp -- /bin/true "$bin"

  cp -fL -- "$HOST_LD" "$src_dir/usr/lib/ld-2.39.so"
  cp -fL -- "$HOST_LIBC" "$src_dir/usr/lib/libc-2.39.so"

  run_libc "$bin" --manual "$src_dir"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$case_dir/libs/usr/lib/ld-2.39.so" "$interp" "D nested mode interpreter mismatch"
  assert_contains "$rpath" "\$ORIGIN/libs" "D nested mode rpath missing libs root"
  assert_contains "$rpath" "\$ORIGIN/libs/usr/lib" "D nested mode rpath missing nested dir"
  assert_file_exists "$case_dir/libs/libc.so.6" "D nested mode libc.so.6 missing/broken"
  assert_symlink_target "$case_dir/libs/libc.so.6" "usr/lib/libc-2.39.so" "D nested mode libc symlink mismatch"

  "$bin" >/dev/null
  ok "manual mode nested libc"
}

test_manual_mode_nested_extra_lib_rpath() {
  local case_dir="$WORK_DIR/d_mode_nested_extra"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_d_nested_extra"
  local ld_name

  mkdir -p -- "$src_dir/base" "$src_dir/extra/deep"
  cp -- /bin/true "$bin"
  patchelf --add-needed libextra.so.1 "$bin"

  ld_name="$(basename -- "$HOST_LD")"
  cp -fL -- "$HOST_LD" "$src_dir/base/$ld_name"
  cp -fL -- "$HOST_LIBC" "$src_dir/base/libc.so.6"
  cp -fL -- "$HOST_LIBC" "$src_dir/extra/deep/libextra.so.1"

  run_libc "$bin" --manual "$src_dir"

  local rpath
  rpath="$(patchelf --print-rpath "$bin")"
  assert_contains "$rpath" "\$ORIGIN/libs/base" "D nested extra mode rpath missing base dir"
  assert_contains "$rpath" "\$ORIGIN/libs/extra/deep" "D nested extra mode rpath missing extra dependency dir"

  ldd "$bin" | grep -Fq "libextra.so.1 =>" || fail "D nested extra dependency was not resolved by ldd"
  ok "manual mode nested extra dependency rpath"
}

test_manual_mode_generic_soname_fix() {
  local case_dir="$WORK_DIR/d_mode_soname"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_d_soname"
  local ld_name

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"
  patchelf --add-needed libcustom.so.2 "$bin"

  ld_name="$(basename -- "$HOST_LD")"
  cp -fL -- "$HOST_LD" "$src_dir/$ld_name"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc.so.6"
  cp -fL -- "$HOST_LIBC" "$src_dir/libcustom.so.2.1"

  run_libc "$bin" --manual "$src_dir" >/dev/null

  assert_symlink_target "$case_dir/libs/libcustom.so.2" "libcustom.so.2.1" "D mode generic soname symlink mismatch"
  ok "manual mode generic soname fix"
}

test_ubuntu_mode() {
  command -v dpkg-deb >/dev/null 2>&1 || {
    skip "ubuntu mode (dpkg-deb missing)"
    return 0
  }

  local case_dir="$WORK_DIR/ubuntu_mode"
  local pkg_root="$case_dir/pkg"
  local deb_file="$case_dir/libc6-test.deb"
  local bin="$case_dir/true_ubuntu"
  local arch

  mkdir -p -- "$pkg_root/DEBIAN" "$pkg_root/usr/lib" "$case_dir"
  cp -- /bin/true "$bin"

  arch="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
  cat >"$pkg_root/DEBIAN/control" <<EOF
Package: libc6-test
Version: 0.0.1
Section: libs
Priority: optional
Architecture: $arch
Maintainer: pwninit-test <test@example.com>
Description: local test package for pwninit ubuntu mode
EOF

  cp -fL -- "$HOST_LD" "$pkg_root/usr/lib/$(basename -- "$HOST_LD")"
  cp -fL -- "$HOST_LIBC" "$pkg_root/usr/lib/libc.so.6"
  dpkg-deb --build "$pkg_root" "$deb_file" >/dev/null

  run_libc "$bin" --ubuntu "$deb_file"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$case_dir/libs/usr/lib/$(basename -- "$HOST_LD")" "$interp" "Ubuntu mode interpreter mismatch"
  assert_contains "$rpath" "\$ORIGIN/libs" "Ubuntu mode rpath missing libs root"
  assert_contains "$rpath" "\$ORIGIN/libs/usr/lib" "Ubuntu mode rpath missing extracted subdir"

  "$bin" >/dev/null
  ok "ubuntu mode (-U/--ubuntu)"
}

test_aio_mode() {
  local case_dir="$WORK_DIR/aio_mode"
  local aio_dir="$case_dir/aio"
  local bin="$case_dir/true_aio"
  local ver="testglibc"
  local selected="${ver}_${AIO_ARCH_DIR}"

  mkdir -p -- "$aio_dir/libs/$selected" "$case_dir"
  cp -- /bin/true "$bin"
  printf '%s\n' "$selected" >"$aio_dir/list"

  cp -fL -- "$HOST_LD" "$aio_dir/libs/$selected/$AIO_DEFAULT_LD"
  cp -fL -- "$HOST_LIBC" "$aio_dir/libs/$selected/libc.so.6"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin" "$ver"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$aio_dir/libs/$selected/$AIO_DEFAULT_LD" "$interp" "AIO mode interpreter mismatch"
  assert_eq "$aio_dir/libs/$selected" "$rpath" "AIO mode rpath mismatch"

  "$bin" >/dev/null
  ok "AIO mode (legacy positional version)"
}

test_aio_old_list_mode() {
  local case_dir="$WORK_DIR/aio_old_mode"
  local aio_dir="$case_dir/aio"
  local bin="$case_dir/true_aio_old"
  local ver="2.36"
  local selected="${ver}-0ubuntu4_${AIO_ARCH_DIR}"

  mkdir -p -- "$aio_dir/libs" "$case_dir"
  cp -- /bin/true "$bin"
  printf '%s\n' "$selected" >"$aio_dir/old_list"

  cat >"$aio_dir/download_old" <<EOF
#!/usr/bin/env bash
set -euo pipefail
sel="\$1"
mkdir -p -- "libs/\$sel"
cp -fL -- "$HOST_LD" "libs/\$sel/$AIO_DEFAULT_LD"
cp -fL -- "$HOST_LIBC" "libs/\$sel/libc.so.6"
printf '%s\n' "\$sel" > ".old_download_called"
EOF
  chmod +x -- "$aio_dir/download_old"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin" "$ver"

  local interp rpath called
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"
  called="$(cat -- "$aio_dir/.old_download_called")"

  assert_eq "$selected" "$called" "AIO old_download selected version mismatch"
  assert_eq "$aio_dir/libs/$selected/$AIO_DEFAULT_LD" "$interp" "AIO old_list interpreter mismatch"
  assert_eq "$aio_dir/libs/$selected" "$rpath" "AIO old_list rpath mismatch"
  assert_file_exists "$aio_dir/libs/$selected/libc.so.6" "AIO old_list libc missing"

  "$bin" >/dev/null
  ok "AIO mode old_list fallback"
}

test_aio_multiple_candidates_noninteractive() {
  local case_dir="$WORK_DIR/aio_multi_mode"
  local aio_dir="$case_dir/aio"
  local bin="$case_dir/true_aio_multi"
  local ver="2.36"
  local selected1="${ver}-0ubuntu4_${AIO_ARCH_DIR}"
  local selected2="${ver}-0ubuntu4.1_${AIO_ARCH_DIR}"

  mkdir -p -- "$aio_dir/libs" "$case_dir"
  cp -- /bin/true "$bin"
  cat >"$aio_dir/list" <<EOF
$selected1
$selected2
EOF

  cat >"$aio_dir/download" <<EOF
#!/usr/bin/env bash
set -euo pipefail
sel="\$1"
mkdir -p -- "libs/\$sel"
cp -fL -- "$HOST_LD" "libs/\$sel/$AIO_DEFAULT_LD"
cp -fL -- "$HOST_LIBC" "libs/\$sel/libc.so.6"
printf '%s\n' "\$sel" > ".download_called"
EOF
  chmod +x -- "$aio_dir/download"

  GLIBC_AIO_DIR="$aio_dir" run_libc "$bin" "$ver" >/dev/null

  local interp rpath called
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"
  called="$(cat -- "$aio_dir/.download_called")"

  assert_eq "$selected1" "$called" "AIO multi non-interactive should select first candidate"
  assert_eq "$aio_dir/libs/$selected1/$AIO_DEFAULT_LD" "$interp" "AIO multi interpreter mismatch"
  assert_eq "$aio_dir/libs/$selected1" "$rpath" "AIO multi rpath mismatch"

  "$bin" >/dev/null
  ok "AIO mode multi candidate non-interactive"
}

test_list_mode() {
  local out
  out="$(run_libc /bin/true --list)"
  assert_contains "$out" "--manual" "list output missing manual mode"
  assert_contains "$out" "--two" "list output missing two mode"
  assert_contains "$out" "--ubuntu" "list output missing ubuntu mode"
  assert_contains "$out" "--docker" "list output missing docker mode"
  assert_contains "$out" "<ver>" "list output missing aio mode"
  ok "list mode (-L/--list)"
}

test_version_mode() {
  local out
  out="$("$PWNINIT_BIN" --version)"
  assert_contains "$out" "pwninit 根目录:" "pwninit version output missing root"
  assert_contains "$out" "内部 libc 模块根目录:" "pwninit version output missing internal libc root"
  ok "version mode"
}

test_config_parser_is_safe() {
  local case_dir="$WORK_DIR/config_safe"
  local conf="$case_dir/pwninit.conf"
  local marker="$case_dir/should_not_exist"
  local out

  mkdir -p -- "$case_dir/aio" "$case_dir/other"
  cat >"$conf" <<EOF
# valid assignment
GLIBC_AIO_DIR=$case_dir/aio
PWNINIT_GLIBC_AIO_DIR=$case_dir/other
BAD_LINE_WITHOUT_EQUALS
EVIL=\$(touch "$marker")
EOF

  out="$(PWNINIT_CONF="$conf" "$PWNINIT_BIN" --version)"
  [[ ! -e "$marker" ]] || fail "config parser executed command substitution"
  assert_contains "$out" "pwninit 根目录:" "version failed with safe config"
  ok "safe config parser"
}

test_doctor_mode() {
  local case_dir="$WORK_DIR/doctor_mode"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_doctor"
  local ld_name

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"
  ld_name="$(basename -- "$HOST_LD")"
  ln -s -- "$HOST_LD" "$src_dir/$ld_name"
  ln -s -- "$HOST_LIBC" "$src_dir/libc.so.6"

  run_libc "$bin" -M "$src_dir" >/dev/null
  run_pwninit --doctor "$bin" >/dev/null
  "$PWNINIT_BIN" --doctor "$bin" >/dev/null
  ok "doctor mode"
}

test_backup_restore_mode() {
  local case_dir="$WORK_DIR/backup_restore"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_backup"
  local ld_name
  local before after

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"
  before="$(patchelf --print-interpreter "$bin")"
  ld_name="$(basename -- "$HOST_LD")"
  ln -s -- "$HOST_LD" "$src_dir/$ld_name"
  ln -s -- "$HOST_LIBC" "$src_dir/libc.so.6"

  run_libc "$bin" -M "$src_dir" >/dev/null
  assert_glob_exists "$case_dir/.pwninit-backups/true_backup.*.bak" "timestamp backup was not created"

  after="$(patchelf --print-interpreter "$bin")"
  [[ "$after" != "$before" ]] || fail "backup restore test did not patch interpreter"

  "$PWNINIT_BIN" --restore "$bin" >/dev/null
  after="$(patchelf --print-interpreter "$bin")"
  assert_eq "$before" "$after" "restore did not recover original interpreter"

  "$PWNINIT_BIN" --list-backups "$bin" | grep -Fq ".pwninit-backups" || fail "list-backups did not show timestamp backups"
  ok "backup restore mode"
}

test_exec_probe_reports_signal() {
  local cc=""
  local case_dir="$WORK_DIR/exec_probe_signal"
  local src_dir="$case_dir/src"
  local bin="$case_dir/crash"
  local out status

  if command -v gcc >/dev/null 2>&1; then
    cc="$(command -v gcc)"
  elif command -v cc >/dev/null 2>&1; then
    cc="$(command -v cc)"
  else
    skip "exec probe signal test (missing gcc/cc)"
    return 0
  fi

  mkdir -p -- "$src_dir"
  cat >"$case_dir/crash.c" <<'EOF'
int main(void) {
  volatile int *p = (int *)0;
  *p = 1;
  return 0;
}
EOF
  "$cc" -o "$bin" "$case_dir/crash.c"
  cp -fL -- "$HOST_LD" "$src_dir/ld-linux-x86-64.so.2"
  cp -fL -- "$HOST_LIBC" "$src_dir/libc.so.6"

  set +e
  out="$(run_libc "$bin" -W "$src_dir/ld-linux-x86-64.so.2" "$src_dir/libc.so.6" 2>&1)"
  status=$?
  set -e
  [[ "$status" -ne 0 ]] || fail "exec probe signal test should fail verification"
  assert_contains "$out" "执行探针发现程序异常退出" "exec probe did not report signal cleanly"
  ok "exec probe reports signal"
}

test_legacy_mode_rejected() {
  local case_dir="$WORK_DIR/legacy_reject"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_legacy"
  local err_file="$case_dir/err.txt"

  mkdir -p -- "$src_dir"
  cp -- /bin/true "$bin"
  ln -s -- "$HOST_LD" "$src_dir/ld-linux-x86-64.so.2" 2>/dev/null || true
  ln -s -- "$HOST_LIBC" "$src_dir/libc.so.6"

  if run_libc "$bin" D "$src_dir" >/dev/null 2>"$err_file"; then
    fail "legacy mode D should be rejected"
  fi

  grep -Fq "旧模式" "$err_file" || fail "legacy mode rejection message mismatch"
  ok "legacy mode rejection (D/L)"
}

test_docker_mode_optional() {
  if [[ "${PWNINIT_TEST_DOCKER:-${CLIBC_TEST_DOCKER:-0}}" != "1" ]]; then
    skip "docker mode (set PWNINIT_TEST_DOCKER=1 to enable)"
    return 0
  fi
  command -v docker >/dev/null 2>&1 || {
    skip "docker mode (docker command missing)"
    return 0
  }
  if ! docker info >/dev/null 2>&1; then
    skip "docker mode (docker daemon unavailable)"
    return 0
  fi

  local case_dir="$WORK_DIR/docker_mode"
  local ctx="$case_dir/context"
  local dockerfile="$ctx/Dockerfile"
  local bin="$case_dir/true_docker"
  local ld_name

  mkdir -p -- "$ctx/lib" "$ctx/bin" "$case_dir"
  cp -- /bin/true "$bin"
  cp -fL -- /bin/true "$ctx/bin/true"

  ld_name="$(basename -- "$HOST_LD")"
  cp -fL -- "$HOST_LD" "$ctx/lib/$ld_name"
  cp -fL -- "$HOST_LIBC" "$ctx/lib/libc.so.6"

  cat >"$dockerfile" <<'EOF'
FROM scratch
COPY bin/true /bin/true
COPY lib/ /lib/
CMD ["/bin/true"]
EOF

  run_libc "$bin" --docker "$dockerfile" "$ctx"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"

  assert_eq "$case_dir/libs/lib/$ld_name" "$interp" "Docker mode interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "Docker mode rpath mismatch"

  "$bin" >/dev/null
  ok "docker mode (-D/--docker)"
}

test_pwninit_integration() {
  local case_dir="$WORK_DIR/pwninit_mode"
  local src_dir="$case_dir/src"
  local bin="$case_dir/true_pwninit"
  local ld_name

  mkdir -p -- "$src_dir" "$case_dir"
  cp -- /bin/true "$bin"
  ld_name="$(basename -- "$HOST_LD")"
  ln -s -- "$HOST_LD" "$src_dir/$ld_name"
  ln -s -- "$HOST_LIBC" "$src_dir/libc.so.6"

  (
    cd "$case_dir"
    "$PWNINIT_BIN" --skip-venv-check --skip-checksec --force-exp ./true_pwninit -M ./src
  )

  assert_file_exists "$case_dir/exp.py" "pwninit did not generate exp.py"
  assert_glob_exists "$case_dir/.pwninit-backups/true_pwninit.*.bak" "pwninit did not create timestamp backup"
  "$(python_cmd)" -m py_compile "$case_dir/exp.py" || fail "generated exp.py is not valid Python"

  local interp rpath
  interp="$(patchelf --print-interpreter "$bin")"
  rpath="$(patchelf --print-rpath "$bin")"
  assert_eq "$case_dir/libs/$ld_name" "$interp" "pwninit interpreter mismatch"
  assert_eq "\$ORIGIN/libs" "$rpath" "pwninit rpath mismatch"

  "$bin" >/dev/null
  ok "pwninit integration"
}

test_pwninit_noninteractive_init_without_libc_args() {
  local case_dir="$WORK_DIR/pwninit_noninteractive"
  local bin="$case_dir/true_plain"

  mkdir -p -- "$case_dir"
  cp -- /bin/true "$bin"

  (
    cd "$case_dir"
    timeout 5s "$PWNINIT_BIN" --skip-venv-check --skip-checksec --skip-exp ./true_plain >/dev/null
  )

  [[ ! -d "$case_dir/libs" ]] || fail "non-interactive init unexpectedly entered libc patch flow"
  "$bin" >/dev/null
  ok "pwninit non-interactive init without libc args"
}

main() {
  require_cmd bash file ldd patchelf awk grep cp ln rm mktemp readlink sha256sum timeout
  [[ -x "$PWNINIT_BIN" ]] || fail "entrypoint not executable: $PWNINIT_BIN"

  detect_host_libs
  detect_binary_arch

  WORK_DIR="$(mktemp -d /tmp/pwninit-smoke.XXXXXX)"
  trap '[[ -n "${WORK_DIR:-}" && -d "${WORK_DIR:-}" ]] && rm -rf -- "$WORK_DIR"' EXIT

  log "workdir: $WORK_DIR"
  log "host ld: $HOST_LD"
  log "host libc: $HOST_LIBC"

  test_list_mode
  test_version_mode
  test_config_parser_is_safe
  test_two_mode
  test_two_mode_repairs_loader_permission
  test_two_mode_autofixes_swapped_order_and_bad_link
  test_wizard_two_mode
  test_auto_missing_prefers_aio
  test_single_libc_mode_from_aio
  test_single_libc_mode_selects_candidate
  test_manual_mode
  test_manual_mode_nested_libc
  test_manual_mode_nested_extra_lib_rpath
  test_manual_mode_generic_soname_fix
  test_ubuntu_mode
  test_legacy_mode_rejected
  test_docker_mode_optional
  test_aio_mode
  test_aio_old_list_mode
  test_aio_multiple_candidates_noninteractive
  test_pwninit_integration
  test_pwninit_noninteractive_init_without_libc_args
  test_doctor_mode
  test_backup_restore_mode
  test_exec_probe_reports_signal

  printf '\n[+] Tests passed: %d, skipped: %d\n' "$PASS_COUNT" "$SKIP_COUNT"
}

main "$@"
