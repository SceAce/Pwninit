#!/usr/bin/env bash
set -euo pipefail

clibc_backup_dir_for() {
  local bin="$1"
  local real dir
  real="$(clibc_realpath "$bin")"
  dir="$(dirname -- "$real")"
  printf '%s\n' "$dir/.pwninit-backups"
}

clibc_backup_base_for() {
  local bin="$1"
  basename -- "$(clibc_realpath "$bin")"
}

clibc_backup_create() {
  local bin="$1"
  shift || true
  local backup_dir base stamp bak meta

  [[ -f "$bin" ]] || clibc_die "备份失败，文件不存在: $bin"

  backup_dir="$(clibc_backup_dir_for "$bin")"
  base="$(clibc_backup_base_for "$bin")"
  stamp="$(date '+%Y%m%d-%H%M%S')-$$"
  bak="$backup_dir/${base}.${stamp}.bak"
  meta="$backup_dir/${base}.${stamp}.meta"

  mkdir -p -- "$backup_dir"
  cp -- "$bin" "$bak"
  {
    printf 'time=%q\n' "$(date '+%Y-%m-%d %H:%M:%S')"
    printf 'binary=%q\n' "$(clibc_realpath "$bin")"
    printf 'backup=%q\n' "$bak"
    printf 'args='
    printf '%q ' "$@"
    printf '\n'
  } >"$meta"

  clibc_log "已创建备份: $bak"
}

clibc_backup_latest() {
  local bin="$1"
  local backup_dir base
  backup_dir="$(clibc_backup_dir_for "$bin")"
  base="$(clibc_backup_base_for "$bin")"

  find "$backup_dir" -maxdepth 1 -type f -name "${base}.*.bak" -print 2>/dev/null |
    sort |
    tail -n 1
}

clibc_backup_restore_latest() {
  local bin="$1"
  local latest
  latest="$(clibc_backup_latest "$bin")"

  if [[ -z "$latest" ]]; then
    local legacy="${bin}.bak"
    if [[ -f "$legacy" ]]; then
      latest="$legacy"
      clibc_warn "未找到新版备份，使用历史 .bak 备份: $legacy"
    fi
  fi

  [[ -n "$latest" && -f "$latest" ]] || clibc_die "没有找到可恢复的备份: $bin"
  cp -f -- "$latest" "$bin"
  chmod u+x -- "$bin" 2>/dev/null || true
  clibc_log "已从备份恢复: $latest -> $bin"
}

clibc_backup_list() {
  local bin="$1"
  local backup_dir base found=0 f
  backup_dir="$(clibc_backup_dir_for "$bin")"
  base="$(clibc_backup_base_for "$bin")"

  while IFS= read -r f; do
    [[ -n "$f" ]] || continue
    found=1
    printf '%s\n' "$f"
  done < <(find "$backup_dir" -maxdepth 1 -type f -name "${base}.*.bak" -print 2>/dev/null | sort)

  if [[ "$found" -eq 0 ]]; then
    clibc_warn "没有找到新版备份: $backup_dir/${base}.*.bak"
  fi
}
