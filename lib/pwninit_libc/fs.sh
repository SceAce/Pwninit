#!/usr/bin/env bash
set -euo pipefail

clibc_realpath() {
  realpath -- "$1"
}

clibc_ensure_elf() {
  [[ -f "$1" ]] || clibc_die "文件不存在: $1"
  local info
  info="$(file -b -- "$1")"
  [[ "$info" == *"ELF "* ]] || clibc_die "不是 ELF 文件: $1"
}
