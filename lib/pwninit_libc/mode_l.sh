#!/usr/bin/env bash
set -euo pipefail

# 安全拷贝：如果源和目标是同一文件，则跳过，避免 cp 返回非 0 导致脚本退出
clibc_cp_into_dir() {
  local src="$1"
  local dir="$2"

  [[ -e "$src" ]] || clibc_die "手动双文件模式：文件不存在: $src"

  local src_real dest dest_real
  src_real="$(clibc_realpath "$src")"
  dest="$dir/$(basename -- "$src")"

  # 如果目标已存在，也取 realpath；否则 dest_real 为空
  if [[ -e "$dest" ]]; then
    dest_real="$(clibc_realpath "$dest")"
  else
    dest_real=""
  fi

  if [[ -n "$dest_real" && "$src_real" == "$dest_real" ]]; then
    clibc_log "跳过复制（源文件和目标文件相同）: $src_real"
    return 0
  fi

  # 目标可能是上一次错误 patch 留下的软链接；先删除，避免 cp 跟随目标软链接覆盖到别的库。
  rm -f -- "$dest"

  # -L: 如果 src 是符号链接，复制其目标内容，但保留用户给定的文件名
  cp -fL -- "$src" "$dest"
}

clibc_mode_l_is_probable_ld() {
  local f="$1"
  local base
  base="$(basename -- "$f")"

  [[ -f "$f" ]] || return 1
  [[ "$base" == libc.so* || "$base" == libc-*.so* || "$base" == *libc*.so* ]] && return 1
  [[ "$base" == ld-linux* || "$base" == ld-*.so* ]] && return 0
  strings -a -- "$f" 2>/dev/null | grep -Eq 'GNU C Library|__libc_start_main' && return 1
  strings -a -- "$f" 2>/dev/null | grep -Eq '/ld-linux|ld-linux|GNU ld.so' && return 0
  return 1
}

clibc_mode_l_is_probable_libc() {
  local f="$1"
  local base
  base="$(basename -- "$f")"

  [[ -f "$f" ]] || return 1
  [[ "$base" == ld-linux* || "$base" == ld-*.so* ]] && return 1
  [[ "$base" == libc.so* || "$base" == libc-*.so* || "$base" == *libc*.so* ]] && return 0
  strings -a -- "$f" 2>/dev/null | grep -Eq 'GNU C Library|__libc_start_main|GLIBC_' && return 0
  return 1
}

clibc_mode_l_validate_or_fix_order() {
  local -n ld_ref="$1"
  local -n libc_ref="$2"
  local current_ld="$ld_ref"
  local current_libc="$libc_ref"
  local tmp

  if clibc_mode_l_is_probable_ld "$current_ld" && clibc_mode_l_is_probable_libc "$current_libc"; then
    return 0
  fi

  if clibc_mode_l_is_probable_libc "$current_ld" && clibc_mode_l_is_probable_ld "$current_libc"; then
    clibc_warn "--two/-W 参数顺序疑似写反，已自动调整为: <ld> <libc>"
    tmp="$current_ld"
    ld_ref="$current_libc"
    libc_ref="$tmp"
    return 0
  fi

  if ! clibc_mode_l_is_probable_ld "$current_ld"; then
    clibc_die "--two/-W 第一个参数应该是 ld/动态解释器，但看起来不是: $current_ld"
  fi
  if ! clibc_mode_l_is_probable_libc "$current_libc"; then
    clibc_die "--two/-W 第二个参数应该是 libc，但看起来不是: $current_libc"
  fi
}

# L 模式：local_libs + ld + libc + ext...
# 输出全局：LD_FILE, LIBC_FILE, RPATH_DIR, SELECTED_VERSION
clibc_mode_l() {
  local local_libs="$1"
  local ld_src="$2"
  local libc_src="$3"
  shift 3
  local -a ext=("$@")

  clibc_mode_l_validate_or_fix_order ld_src libc_src

  clibc_cp_into_dir "$ld_src" "$local_libs"
  clibc_cp_into_dir "$libc_src" "$local_libs"

  local f
  for f in "${ext[@]}"; do
    clibc_cp_into_dir "$f" "$local_libs"
  done

  LD_FILE="$local_libs/$(basename -- "$ld_src")"
  LIBC_FILE="$local_libs/$(basename -- "$libc_src")"
  RPATH_DIR="$(clibc_mode_l_build_rpath "$local_libs")"
  SELECTED_VERSION="$(clibc_mode_l_selected_desc)"
}

clibc_mode_libc_only_find_ld() {
  local arch_dir="$1"
  local default_ld="$2"
  local libc_src="$3"
  local choice="${4:-${PWNINIT_LIBC_MATCH:-${PWNINIT_LIBC_INDEX:-}}}"

  local aio="${GLIBC_AIO_DIR:-$HOME/CTF_PWN/tools/glibc-all-in-one}"
  local libs_dir="$aio/libs"
  local inferred series
  local -a candidates=()
  local -a exact_candidates=()
  local -a usable_dirs=()
  local -a usable_lds=()
  local dir ld base idx selection

  [[ -d "$libs_dir" ]] || clibc_die "单 libc 模式：glibc-all-in-one libs 目录不存在: $libs_dir"

  inferred="$(clibc_ubuntu_guess_version_from_elf "$libc_src" || true)"
  [[ -n "$inferred" ]] || clibc_die "单 libc 模式：无法从 libc 推断版本: $libc_src"

  series="$(clibc_glibc_series_from_version_str "$inferred" || true)"
  [[ -n "$series" ]] || clibc_die "单 libc 模式：推断出的版本无效: $inferred"

  clibc_log "单 libc 模式：libc=$libc_src，推断版本=$inferred，series=$series" >&2
  clibc_log "单 libc 模式：正在从 glibc-all-in-one 查找 ld: $libs_dir" >&2

  mapfile -t candidates < <(
    find "$libs_dir" -mindepth 1 -maxdepth 1 -type d -name "*${series}*_${arch_dir}" -print 2>/dev/null |
      sort -V
  )

  [[ "${#candidates[@]}" -gt 0 ]] || {
    clibc_die "单 libc 模式：glibc-all-in-one 中找不到匹配目录 series=$series arch=$arch_dir"
  }

  if [[ "$inferred" != "$series" ]]; then
    for dir in "${candidates[@]}"; do
      base="$(basename -- "$dir")"
      [[ "$base" == *"$inferred"* ]] && exact_candidates+=("$dir")
    done
    if [[ "${#exact_candidates[@]}" -gt 0 ]]; then
      candidates=("${exact_candidates[@]}")
    fi
  fi

  for dir in "${candidates[@]}"; do
    ld="$dir/$default_ld"
    [[ -f "$ld" ]] || {
      ld="$(find "$dir" -maxdepth 1 -type f \( -name 'ld-*.so*' -o -name 'ld-linux*.so*' \) -print -quit 2>/dev/null || true)"
    }
    [[ -n "$ld" && -f "$ld" ]] || continue
    usable_dirs+=("$dir")
    usable_lds+=("$ld")
  done

  [[ "${#usable_dirs[@]}" -gt 0 ]] || {
    clibc_die "单 libc 模式：匹配到目录，但里面找不到 ld 文件: ${candidates[*]}"
  }

  idx=0
  if [[ -n "$choice" ]]; then
    if [[ "$choice" =~ ^[0-9]+$ ]]; then
      [[ "$choice" -ge 1 && "$choice" -le "${#usable_dirs[@]}" ]] || {
        clibc_warn "单 libc 模式：可选候选如下:" >&2
        for idx in "${!usable_dirs[@]}"; do
          clibc_warn "  $((idx + 1))) $(basename -- "${usable_dirs[$idx]}") -> $(basename -- "${usable_lds[$idx]}")" >&2
        done
        clibc_die "单 libc 模式：--libc-index 超出范围: $choice"
      }
      idx=$((choice - 1))
    else
      local -a matched=()
      for idx in "${!usable_dirs[@]}"; do
        base="$(basename -- "${usable_dirs[$idx]}")"
        [[ "$base" == "$choice" || "$base" == *"$choice"* ]] && matched+=("$idx")
      done
      [[ "${#matched[@]}" -gt 0 ]] || {
        clibc_warn "单 libc 模式：可选候选如下:" >&2
        for idx in "${!usable_dirs[@]}"; do
          clibc_warn "  $((idx + 1))) $(basename -- "${usable_dirs[$idx]}") -> $(basename -- "${usable_lds[$idx]}")" >&2
        done
        clibc_die "单 libc 模式：找不到匹配 --libc-version 的候选: $choice"
      }
      [[ "${#matched[@]}" -eq 1 ]] || clibc_die "单 libc 模式：--libc-version 匹配到多个候选，请使用更具体的版本片段或 --libc-index: $choice"
      idx="${matched[0]}"
    fi
  elif [[ "${#usable_dirs[@]}" -gt 1 ]]; then
    clibc_warn "单 libc 模式：匹配到多个 glibc 目录:" >&2
    for idx in "${!usable_dirs[@]}"; do
      clibc_warn "  $((idx + 1))) $(basename -- "${usable_dirs[$idx]}") -> $(basename -- "${usable_lds[$idx]}")" >&2
    done
    if [[ -t 0 ]]; then
      read -r -p "请选择 glibc 目录序号 [1]: " selection || true
      selection="${selection:-1}"
      [[ "$selection" =~ ^[0-9]+$ && "$selection" -ge 1 && "$selection" -le "${#usable_dirs[@]}" ]] ||
        clibc_die "单 libc 模式：选择无效: $selection"
      idx=$((selection - 1))
    else
      idx=0
      clibc_warn "单 libc 模式：非交互环境自动选择第一个；可用 --libc-index N 或 --libc-version <版本/目录片段> 指定。" >&2
    fi
  fi

  clibc_log "单 libc 模式：选择 glibc 目录: $(basename -- "${usable_dirs[$idx]}")" >&2
  printf '%s\n' "${usable_lds[$idx]}"
}

clibc_mode_libc_only() {
  local local_libs="$1"
  local arch_dir="$2"
  local default_ld="$3"
  local libc_src="$4"
  local choice="${5:-}"
  local ld_src

  [[ -f "$libc_src" ]] || clibc_die "单 libc 模式：libc 文件不存在: $libc_src"
  clibc_is_elf_file "$libc_src" || clibc_die "单 libc 模式：不是 ELF 文件: $libc_src"

  ld_src="$(clibc_mode_libc_only_find_ld "$arch_dir" "$default_ld" "$libc_src" "$choice")"
  clibc_mode_l "$local_libs" "$ld_src" "$libc_src"
  SELECTED_VERSION="单 libc 模式 ($(basename -- "$libc_src") + $(basename -- "$ld_src"))"
}
