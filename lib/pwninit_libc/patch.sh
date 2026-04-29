#!/usr/bin/env bash
set -euo pipefail

clibc_patch_binary() {
  local bin="$1" ld="$2" rpath="$3"

  clibc_log "--------------------------------------"
  clibc_log "目标文件: $bin"
  clibc_log "LD:     $ld"
  clibc_log "RPATH:  $rpath"
  clibc_log "--------------------------------------"

  patchelf --set-interpreter "$ld" --force-rpath --set-rpath "$rpath" "$bin"
}

clibc_normalize_runtime_permissions() {
  local bin="$1"
  local ld="$2"
  local libs_dir="$3"

  chmod u+x -- "$bin" 2>/dev/null || clibc_warn "保持目标可执行权限失败: $bin"

  if [[ -d "$libs_dir" ]]; then
    find "$libs_dir" -type d -exec chmod u+rwx {} + 2>/dev/null ||
      clibc_warn "规范化部分库目录权限失败: $libs_dir"
    find "$libs_dir" -type f -name '*.so*' -exec chmod u+rw {} + 2>/dev/null ||
      clibc_warn "规范化部分共享库权限失败: $libs_dir"
  fi

  if [[ -e "$ld" ]]; then
    chmod u+rx -- "$ld" 2>/dev/null || clibc_warn "设置解释器可执行权限失败: $ld"
  fi
}

clibc_warn_needed_path_entries() {
  local bin="$1"
  local line needed found=0

  command -v readelf >/dev/null 2>&1 || return 0
  while IFS= read -r line; do
    needed="$(awk -F'[][]' '{print $2}' <<<"$line")"
    [[ -n "$needed" ]] || continue
    if [[ "$needed" == */* ]]; then
      clibc_warn "NEEDED 中包含路径 '$needed' ($bin)，这可能绕过 RPATH。"
      found=1
    fi
  done < <(readelf -d -- "$bin" 2>/dev/null | grep NEEDED || true)

  if [[ "$found" -eq 1 ]]; then
    clibc_warn "建议使用 patchelf --replace-needed '<path>' '<soname>' 规范化带路径的 NEEDED 条目。"
  fi
}

clibc_fix_libc_symlink() {
  local libs_dir="$1"
  local libc_file="$2"
  local libs_real libc_real libc_rel

  [[ -e "$libc_file" ]] || clibc_die "修复 libc 软链接时发现 libc 文件不存在: $libc_file"
  libs_real="$(clibc_realpath "$libs_dir")"
  libc_real="$(clibc_realpath "$libc_file")"

  if [[ "$libc_real" != "$libs_real"/* ]]; then
    clibc_warn "libc 不在 libs 目录内，跳过软链接修复: $libc_real"
    return 0
  fi

  libc_rel="${libc_real#"$libs_real"/}"

  # 目标已经是 libs/libc.so.6 自身，跳过避免自引用链接
  if [[ "$libc_rel" == "libc.so.6" ]]; then
    clibc_log "libc 已经是 libc.so.6，跳过软链接修复。"
    return 0
  fi

  rm -f -- "$libs_real/libc.so.6"
  ln -sf -- "$libc_rel" "$libs_real/libc.so.6"
  clibc_log "已修复链接: libs/libc.so.6 -> $libc_rel"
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
    clibc_warn "未找到 readelf，跳过通用 soname 链接修复。"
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
    clibc_log "已修复链接: libs/$soname -> $rel"
    fixed=$((fixed + 1))
  done < <(clibc_binary_needed_libs_local "$bin")

  clibc_debug "已修复通用 soname 链接数量: $fixed"
}
