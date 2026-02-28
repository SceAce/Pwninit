#!/usr/bin/env bash
set -euo pipefail

clibc_patch_binary() {
  local bin="$1" ld="$2" rpath="$3"

  clibc_log "--------------------------------------"
  clibc_log "Target: $bin"
  clibc_log "LD:     $ld"
  clibc_log "RPATH:  $rpath"
  clibc_log "--------------------------------------"

  patchelf --set-interpreter "$ld" --force-rpath --set-rpath "$rpath" "$bin"
}

clibc_warn_needed_path_entries() {
  local bin="$1"
  local line needed found=0

  command -v readelf >/dev/null 2>&1 || return 0
  while IFS= read -r line; do
    needed="$(awk -F'[][]' '{print $2}' <<<"$line")"
    [[ -n "$needed" ]] || continue
    if [[ "$needed" == */* ]]; then
      clibc_warn "NEEDED contains path '$needed' in $bin; this can bypass RPATH."
      found=1
    fi
  done < <(readelf -d -- "$bin" 2>/dev/null | grep NEEDED || true)

  if [[ "$found" -eq 1 ]]; then
    clibc_warn "Tip: use patchelf --replace-needed '<path>' '<soname>' to normalize path-like NEEDED entries."
  fi
}

clibc_fix_libc_symlink() {
  local libs_dir="$1"
  local libc_file="$2"
  local libs_real libc_real libc_rel

  [[ -e "$libc_file" ]] || clibc_die "libc file missing for symlink fix: $libc_file"
  libs_real="$(clibc_realpath "$libs_dir")"
  libc_real="$(clibc_realpath "$libc_file")"

  if [[ "$libc_real" != "$libs_real"/* ]]; then
    clibc_warn "libc is outside libs dir, skip symlink fix: $libc_real"
    return 0
  fi

  libc_rel="${libc_real#"$libs_real"/}"

  # 目标已经是 libs/libc.so.6 自身，跳过避免自引用链接
  if [[ "$libc_rel" == "libc.so.6" ]]; then
    clibc_log "libc is already libc.so.6; skip symlink fix."
    return 0
  fi

  rm -f -- "$libs_real/libc.so.6"
  ln -sf -- "$libc_rel" "$libs_real/libc.so.6"
  clibc_log "Fixed link: libs/libc.so.6 -> $libc_rel"
}

clibc_binary_needed_libs_local() {
  local bin="$1"
  readelf -d -- "$bin" 2>/dev/null |
    awk -F'[][]' '/NEEDED/ {print $2}' |
    sort -u
}

clibc_fix_needed_soname_links() {
  local bin="$1"
  local libs_dir="$2"
  local libs_real

  if ! command -v readelf >/dev/null 2>&1; then
    clibc_warn "readelf not found; skip generic soname link fix."
    return 0
  fi

  libs_real="$(clibc_realpath "$libs_dir")"
  local soname candidate candidate_real rel fixed=0

  while IFS= read -r soname; do
    [[ -n "$soname" ]] || continue
    [[ "$soname" == *.so* ]] || continue

    if [[ -e "$libs_real/$soname" || -L "$libs_real/$soname" ]]; then
      continue
    fi

    candidate="$(find "$libs_real" \( -type f -o -type l \) -name "${soname}*" -print | grep -v "/${soname}$" | head -n 1 || true)"
    [[ -n "$candidate" ]] || continue

    candidate_real="$(clibc_realpath "$candidate" 2>/dev/null || true)"
    [[ -n "$candidate_real" ]] || continue
    [[ "$candidate_real" == "$libs_real"/* ]] || continue

    rel="${candidate_real#"$libs_real"/}"
    [[ -n "$rel" && "$rel" != "$candidate_real" ]] || continue

    ln -sfn -- "$rel" "$libs_real/$soname"
    clibc_log "Fixed link: libs/$soname -> $rel"
    fixed=$((fixed + 1))
  done < <(clibc_binary_needed_libs_local "$bin")

  clibc_debug "Generic soname links fixed: $fixed"
}
