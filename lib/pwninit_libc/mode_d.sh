#!/usr/bin/env bash
set -euo pipefail

clibc_find_first_elf_by_name() {
  local base_dir="$1"
  local kind="$2"
  local f mime

  while IFS= read -r -d '' f; do
    mime="$(file -Lb -- "$f" || true)"
    case "$kind" in
      ld)
        if [[ "$mime" == *"ELF "* && "$mime" == *"shared object"* ]]; then
          printf '%s\n' "$f"
          return 0
        fi
        ;;
      libc)
        if [[ "$mime" == *"ELF "* && "$mime" == *"shared object"* ]]; then
          printf '%s\n' "$f"
          return 0
        fi
        ;;
      *)
        return 1
        ;;
    esac
  done < <(
    if [[ "$kind" == "ld" ]]; then
      find "$base_dir" \( -type f -o -type l \) \
        \( -name 'ld-*.so*' -o -name 'ld-linux*.so*' \) -print0 2>/dev/null
    else
      find "$base_dir" \( -type f -o -type l \) \
        \( -name 'libc.so.6' -o -name 'libc-*.so*' \) -print0 2>/dev/null
    fi
  )

  return 1
}

clibc_mode_d_build_rpath() {
  local local_libs="$1"

  local rpath="\$ORIGIN/libs"
  local dir rel candidate

  while IFS= read -r dir; do
    [[ -n "$dir" ]] || continue
    [[ "$dir" == "$local_libs" ]] && continue
    [[ "$dir" == "$local_libs"/* ]] || continue
    rel="${dir#"$local_libs"/}"
    [[ -n "$rel" && "$rel" != "$dir" ]] || continue
    candidate="\$ORIGIN/libs/$rel"
    case ":$rpath:" in
      *":$candidate:"*) ;;
      *) rpath="${rpath}:$candidate" ;;
    esac
  done < <(
    find "$local_libs" \( -type f -o -type l \) -name '*.so*' -printf '%h\n' 2>/dev/null |
      sort -u
  )

  printf '%s\n' "$rpath"
}

clibc_mode_l_build_rpath() {
  local local_libs="$1"

  local rpath="\$ORIGIN/libs"
  local dir rel candidate

  while IFS= read -r dir; do
    [[ -n "$dir" ]] || continue
    [[ "$dir" == "$local_libs" ]] && continue
    [[ "$dir" == "$local_libs"/* ]] || continue
    rel="${dir#"$local_libs"/}"
    [[ -n "$rel" && "$rel" != "$dir" ]] || continue
    candidate="\$ORIGIN/libs/$rel"
    case ":$rpath:" in
      *":$candidate:"*) ;;
      *) rpath="${rpath}:$candidate" ;;
    esac
  done < <(
    find "$local_libs" \( -type f -o -type l \) -name '*.so*' -printf '%h\n' 2>/dev/null |
      sort -u
  )

  printf '%s\n' "$rpath"
}

clibc_mode_d_selected_desc() {
  local src_dir="$1"
  printf '目录扫描模式 (%s)' "$src_dir"
}

clibc_mode_l_selected_desc() {
  printf '手动双文件模式'
}

clibc_mode_d_log_rpath_dirs() {
  local rpath="$1"
  local count
  count="$(awk -F: '{print NF}' <<<"$rpath")"
  clibc_debug "RPATH 覆盖目录数量: $count"
}

clibc_mode_d_validate_dir() {
  local src_dir="$1"
  [[ -d "$src_dir" ]] || clibc_die "目录扫描模式：不是目录: $src_dir"
}

clibc_mode_d_refresh_libs() {
  local local_libs="$1"
  local src_dir="$2"
  local local_libs_real="$3"

  if [[ "$src_dir" != "$local_libs_real" ]]; then
    clibc_log "刷新本地库目录: $local_libs"
    find "$local_libs" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
    clibc_log "复制依赖库到: $local_libs"
    # -L: resolve symlinks to concrete files,避免把绝对链接带进题目目录
    cp -aL -- "$src_dir"/. "$local_libs"/
  fi
}

clibc_mode_d_resolve_core_libs() {
  local local_libs="$1"

  LD_FILE="$(clibc_find_first_elf_by_name "$local_libs" ld || true)"
  LIBC_FILE="$(clibc_find_first_elf_by_name "$local_libs" libc || true)"

  [[ -n "$LD_FILE" && -n "$LIBC_FILE" ]] || {
    clibc_die "目录扫描模式：无法在 $local_libs 中找到有效的 ld/libc (ld='$LD_FILE', libc='$LIBC_FILE')"
  }
}

# 输出全局：LD_FILE, LIBC_FILE, RPATH_DIR, SELECTED_VERSION
clibc_mode_d() {
  local local_libs="$1"
  local src_dir
  local local_libs_real
  src_dir="$(clibc_realpath "$2")"
  local_libs_real="$(clibc_realpath "$local_libs")"
  clibc_mode_d_validate_dir "$src_dir"

  clibc_log "扫描依赖目录: $src_dir"
  clibc_mode_d_refresh_libs "$local_libs" "$src_dir" "$local_libs_real"
  clibc_mode_d_resolve_core_libs "$local_libs"

  RPATH_DIR="$(clibc_mode_d_build_rpath "$local_libs")"
  clibc_mode_d_log_rpath_dirs "$RPATH_DIR"
  SELECTED_VERSION="$(clibc_mode_d_selected_desc "$src_dir")"
}
