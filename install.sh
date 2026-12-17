#!/usr/bin/env bash
set -euo pipefail

REPO="SceAce/Pwninit"
PREFIX="${HOME}/.local/bin"
GLIBC_DIR="${GLIBC_AIO_DIR:-${PWNINIT_GLIBC_ROOT:-}}"
MODE="auto"
VERSION=""
LOCAL_BINARY=""
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
TMP_DOWNLOAD_DIR=""
trap '[[ -z "${TMP_DOWNLOAD_DIR:-}" ]] || rm -rf -- "$TMP_DOWNLOAD_DIR"' EXIT

log() { printf '[*] %s\n' "$*"; }
ok() { printf '[+] %s\n' "$*"; }
warn() { printf '[!] %s\n' "$*" >&2; }
die() {
  printf '[-] %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
用法: ./install.sh [选项]

选项:
  --glibc-dir <dir>   指定 glibc-all-in-one 安装目录
  --prefix <dir>      安装目录（默认: ~/.local/bin）
  --source            从源码编译安装（cargo build --release）
  --release           下载 GitHub Release 预编译二进制
  --binary <path>     安装本地已编译好的二进制
  --version <tag>     指定 Release 版本（如 v2.0.0）
  -h, --help          显示帮助

默认行为:
  仓库中存在 Cargo.toml 且系统有 cargo 时从源码编译，否则从 Release 下载。
  安装前必须找到 glibc-all-in-one 目录，否则安装会中止。
EOF
}

expand_home() {
  local p="$1"
  # shellcheck disable=SC2088
  case "$p" in
    "~") printf '%s\n' "$HOME" ;;
    "~/"*) printf '%s\n' "${HOME}/${p#~/}" ;;
    *) printf '%s\n' "$p" ;;
  esac
}

is_glibc_aio_dir() {
  local dir="$1"
  [[ -d "$dir" ]] || return 1
  [[ -d "$dir/glibc_aio" ]] && return 0
  [[ -d "$dir/legacy" ]] && return 0
  [[ -f "$dir/list" ]] && return 0
  [[ -d "$dir/libs" ]] && return 0
  [[ -f "$dir/download" ]] && return 0
  [[ -f "$dir/old_list" ]] && return 0
  return 1
}

find_glibc_dir() {
  local candidate
  if [[ -n "$GLIBC_DIR" ]]; then
    GLIBC_DIR="$(expand_home "$GLIBC_DIR")"
    is_glibc_aio_dir "$GLIBC_DIR" || die "指定的 glibc-all-in-one 目录无效: $GLIBC_DIR"
    return 0
  fi

  local -a candidates=(
    "${HOME}/CTF_PWN/tools/glibc-all-in-one"
    "${HOME}/glibc-all-in-one"
    "${HOME}/tools/glibc-all-in-one"
    "${HOME}/CTF_PWN/glibc-all-in-one"
    "${HOME}/.local/share/glibc-all-in-one"
    "${PWD}/glibc-all-in-one"
    "${PWD}"
  )
  for candidate in "${candidates[@]}"; do
    if is_glibc_aio_dir "$candidate"; then
      GLIBC_DIR="$candidate"
      log "自动找到 glibc-all-in-one: $GLIBC_DIR"
      return 0
    fi
  done

  if [[ -t 0 ]]; then
    while true; do
      printf '请输入 glibc-all-in-one 安装目录（留空退出）: ' >&2
      local input=""
      read -r input || true
      [[ -n "$input" ]] || break
      input="$(expand_home "$input")"
      if is_glibc_aio_dir "$input"; then
        GLIBC_DIR="$input"
        return 0
      fi
      warn "该目录不像 glibc-all-in-one 安装目录: $input"
    done
  fi

  cat >&2 <<EOF
[-] 未找到 glibc-all-in-one 安装目录，安装中止。

pwninit 的 libc 下载、检索和版本管理功能依赖 glibc-all-in-one。
请先安装：

  git clone https://github.com/matrix1001/glibc-all-in-one.git
  cd glibc-all-in-one
  pip install -e .

然后重新运行：

  ./install.sh --glibc-dir /path/to/glibc-all-in-one

也可以通过环境变量 GLIBC_AIO_DIR 指定该目录。
EOF
  exit 1
}

detect_arch() {
  case "$(uname -m)" in
    x86_64|amd64) printf 'x86_64\n' ;;
    aarch64|arm64) printf 'aarch64\n' ;;
    *) die "不支持的架构: $(uname -m)" ;;
  esac
}

download_release() {
  local arch asset base_url expected actual
  arch="$(detect_arch)"
  asset="pwninit-linux-${arch}"
  if [[ -n "$VERSION" ]]; then
    base_url="https://github.com/${REPO}/releases/download/${VERSION}"
  else
    base_url="https://github.com/${REPO}/releases/latest/download"
  fi

  local tmpdir
  tmpdir="$(mktemp -d)"
  TMP_DOWNLOAD_DIR="$tmpdir"
  log "下载 Release 二进制: ${base_url}/${asset}"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 2 --connect-timeout 15 -o "${tmpdir}/${asset}" "${base_url}/${asset}" || die "下载失败"
    curl -fL --retry 2 --connect-timeout 15 -o "${tmpdir}/${asset}.sha256" "${base_url}/${asset}.sha256" 2>/dev/null || true
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "${tmpdir}/${asset}" "${base_url}/${asset}" || die "下载失败"
    wget -q -O "${tmpdir}/${asset}.sha256" "${base_url}/${asset}.sha256" 2>/dev/null || true
  else
    die "需要 curl 或 wget 下载 Release"
  fi

  if [[ -s "${tmpdir}/${asset}.sha256" ]]; then
    expected="$(awk '{print $1}' "${tmpdir}/${asset}.sha256")"
    if command -v sha256sum >/dev/null 2>&1; then
      actual="$(sha256sum "${tmpdir}/${asset}" | awk '{print $1}')"
    elif command -v shasum >/dev/null 2>&1; then
      actual="$(shasum -a 256 "${tmpdir}/${asset}" | awk '{print $1}')"
    else
      warn "找不到 sha256sum/shasum，跳过校验"
      actual="$expected"
    fi
    [[ "$actual" == "$expected" ]] || die "SHA256 校验失败"
    log "SHA256 校验通过"
  else
    warn "Release 未提供 .sha256，跳过校验"
  fi
  LOCAL_BINARY="${tmpdir}/${asset}"
}

install_binary() {
  local src="$1"
  [[ -f "$src" ]] || die "找不到二进制文件: $src"
  mkdir -p "$PREFIX"
  local tmp="${PREFIX}/.pwninit.tmp.$$"
  cp -- "$src" "$tmp"
  chmod 755 "$tmp"
  mv -f -- "$tmp" "${PREFIX}/pwninit"
  ok "已安装: ${PREFIX}/pwninit"
}

write_config() {
  local conf_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/pwninit"
  local conf_file="${conf_dir}/config.toml"
  mkdir -p "$conf_dir"
  if "${PREFIX}/pwninit" config set glibc_root "$GLIBC_DIR" >/dev/null 2>&1; then
    log "已写入配置: $conf_file"
    return 0
  fi
  local escaped
  escaped="$(printf '%s' "$GLIBC_DIR" | sed 's/\\/\\\\/g; s/"/\\"/g')"
  if [[ -f "$conf_file" ]] && grep -q '^glibc_root' "$conf_file"; then
    sed -i.bak "s|^glibc_root.*|glibc_root = \"${escaped}\"|" "$conf_file"
  else
    printf 'glibc_root = "%s"\n' "$escaped" >>"$conf_file"
  fi
  log "已写入配置: $conf_file"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --glibc-dir)
      [[ $# -ge 2 ]] || die "--glibc-dir 需要参数"
      GLIBC_DIR="$2"
      shift 2
      ;;
    --prefix)
      [[ $# -ge 2 ]] || die "--prefix 需要参数"
      PREFIX="$2"
      shift 2
      ;;
    --source) MODE="source"; shift ;;
    --release) MODE="release"; shift ;;
    --binary)
      [[ $# -ge 2 ]] || die "--binary 需要参数"
      LOCAL_BINARY="$2"
      MODE="binary"
      shift 2
      ;;
    --version)
      [[ $# -ge 2 ]] || die "--version 需要参数"
      VERSION="$2"
      shift 2
      ;;
    -h|--help) usage; exit 0 ;;
    *) die "未知选项: $1" ;;
  esac
done

[[ "$(uname -s)" == "Linux" ]] || die "pwninit 仅支持 Linux（当前系统: $(uname -s)）"

find_glibc_dir
GLIBC_DIR="$(cd -- "$GLIBC_DIR" && pwd -P)"

case "$MODE" in
  binary)
    [[ -f "$LOCAL_BINARY" ]] || die "找不到 --binary 指定的文件: $LOCAL_BINARY"
    ;;
  source)
    command -v cargo >/dev/null 2>&1 || die "--source 需要 Rust/Cargo"
    log "编译 pwninit（cargo build --release）"
    (cd "$ROOT" && cargo build --release)
    LOCAL_BINARY="${ROOT}/target/release/pwninit"
    ;;
  release)
    download_release
    ;;
  auto)
    if [[ -f "${ROOT}/Cargo.toml" ]] && command -v cargo >/dev/null 2>&1; then
      log "检测到源码和 Cargo，从源码编译"
      (cd "$ROOT" && cargo build --release)
      LOCAL_BINARY="${ROOT}/target/release/pwninit"
    else
      download_release
    fi
    ;;
esac

install_binary "$LOCAL_BINARY"
if [[ -n "$TMP_DOWNLOAD_DIR" ]]; then
  rm -rf -- "$TMP_DOWNLOAD_DIR"
  TMP_DOWNLOAD_DIR=""
fi
mkdir -p "${HOME}/.local/share/pwninit" "${HOME}/.cache/pwninit"
write_config

ok "安装完成"
case ":${PATH}:" in
  *":${PREFIX}:"*) ;;
  *)
    warn "当前 PATH 中没有 ${PREFIX}，请执行："
    printf '  export PATH="%s:$PATH"\n' "$PREFIX"
    ;;
esac
printf '[*] 接下来可以运行: pwninit --help\n'
