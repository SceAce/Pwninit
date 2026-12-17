#!/usr/bin/env bash
set -euo pipefail

PREFIX="${HOME}/.local/bin"
TARGET="${PREFIX}/pwninit"
PURGE=0

usage() {
  cat <<'EOF'
用法: ./uninstall.sh [--prefix <dir>] [--purge]

选项:
  --prefix <dir>  安装目录（默认: ~/.local/bin）
  --purge         同时删除配置、数据目录和缓存目录
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || { echo "[-] --prefix 需要参数" >&2; exit 1; }
      PREFIX="$2"
      TARGET="${PREFIX}/pwninit"
      shift 2
      ;;
    --purge) PURGE=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "[-] 未知选项: $1" >&2; exit 1 ;;
  esac
done

if [[ -e "$TARGET" || -L "$TARGET" ]]; then
  rm -f -- "$TARGET"
  echo "[*] 已删除: $TARGET"
else
  echo "[*] 未找到已安装的 pwninit: $TARGET"
fi

if [[ "$PURGE" -eq 1 ]]; then
  CONF_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/pwninit"
  rm -rf -- "$CONF_DIR" "${HOME}/.local/share/pwninit" "${HOME}/.cache/pwninit"
  echo "[*] 已删除配置、数据目录和缓存目录"
else
  echo "[*] 保留配置、数据目录和缓存目录（使用 --purge 可一并删除）"
fi
echo "[*] glibc-all-in-one 目录未被修改"
