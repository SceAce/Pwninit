#!/usr/bin/env bash
set -euo pipefail

# 项目根从入口传入；也允许外部覆写（比如安装后）
: "${CLIBC_ROOT:=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)}"

clibc_source_conf_preserve_env() {
  local file="$1"
  [[ -f "$file" ]] || return 0

  local env_glibc_aio_set=0 env_glibc_aio_val=""
  local env_ubuntu_cache_set=0 env_ubuntu_cache_val=""
  local env_docker_cache_set=0 env_docker_cache_val=""
  local env_proxy_set=0 env_proxy_val=""
  local env_https_proxy_set=0 env_https_proxy_val=""
  local env_http_proxy_set=0 env_http_proxy_val=""
  local env_debug_set=0 env_debug_val=""
  local env_ubuntu_main_pool_set=0 env_ubuntu_main_pool_val=""
  local env_ubuntu_ddeb_pool_set=0 env_ubuntu_ddeb_pool_val=""

  if [[ ${GLIBC_AIO_DIR+x} ]]; then
    env_glibc_aio_set=1
    env_glibc_aio_val="$GLIBC_AIO_DIR"
  fi
  if [[ ${CLIBC_UBUNTU_CACHE_DIR+x} ]]; then
    env_ubuntu_cache_set=1
    env_ubuntu_cache_val="$CLIBC_UBUNTU_CACHE_DIR"
  fi
  if [[ ${CLIBC_DOCKER_CACHE_DIR+x} ]]; then
    env_docker_cache_set=1
    env_docker_cache_val="$CLIBC_DOCKER_CACHE_DIR"
  fi
  if [[ ${CLIBC_PROXY+x} ]]; then
    env_proxy_set=1
    env_proxy_val="$CLIBC_PROXY"
  fi
  if [[ ${CLIBC_HTTPS_PROXY+x} ]]; then
    env_https_proxy_set=1
    env_https_proxy_val="$CLIBC_HTTPS_PROXY"
  fi
  if [[ ${CLIBC_HTTP_PROXY+x} ]]; then
    env_http_proxy_set=1
    env_http_proxy_val="$CLIBC_HTTP_PROXY"
  fi
  if [[ ${CLIBC_DEBUG+x} ]]; then
    env_debug_set=1
    env_debug_val="$CLIBC_DEBUG"
  fi
  if [[ ${CLIBC_UBUNTU_MAIN_POOL_URL+x} ]]; then
    env_ubuntu_main_pool_set=1
    env_ubuntu_main_pool_val="$CLIBC_UBUNTU_MAIN_POOL_URL"
  fi
  if [[ ${CLIBC_UBUNTU_DDEB_POOL_URL+x} ]]; then
    env_ubuntu_ddeb_pool_set=1
    env_ubuntu_ddeb_pool_val="$CLIBC_UBUNTU_DDEB_POOL_URL"
  fi

  # shellcheck source=/dev/null
  source "$file"

  if [[ "$env_glibc_aio_set" -eq 1 ]]; then
    GLIBC_AIO_DIR="$env_glibc_aio_val"
  fi
  if [[ "$env_ubuntu_cache_set" -eq 1 ]]; then
    CLIBC_UBUNTU_CACHE_DIR="$env_ubuntu_cache_val"
  fi
  if [[ "$env_docker_cache_set" -eq 1 ]]; then
    CLIBC_DOCKER_CACHE_DIR="$env_docker_cache_val"
  fi
  if [[ "$env_proxy_set" -eq 1 ]]; then
    CLIBC_PROXY="$env_proxy_val"
  fi
  if [[ "$env_https_proxy_set" -eq 1 ]]; then
    CLIBC_HTTPS_PROXY="$env_https_proxy_val"
  fi
  if [[ "$env_http_proxy_set" -eq 1 ]]; then
    CLIBC_HTTP_PROXY="$env_http_proxy_val"
  fi
  if [[ "$env_debug_set" -eq 1 ]]; then
    CLIBC_DEBUG="$env_debug_val"
  fi
  if [[ "$env_ubuntu_main_pool_set" -eq 1 ]]; then
    CLIBC_UBUNTU_MAIN_POOL_URL="$env_ubuntu_main_pool_val"
  fi
  if [[ "$env_ubuntu_ddeb_pool_set" -eq 1 ]]; then
    CLIBC_UBUNTU_DDEB_POOL_URL="$env_ubuntu_ddeb_pool_val"
  fi
}

# 可选配置（优先级：default < user < CLIBC_CONF）
CLIBC_CONF_DEFAULT="$CLIBC_ROOT/etc/clibc.conf"
CLIBC_CONF_USER="${XDG_CONFIG_HOME:-$HOME/.config}/clibc/config"
if [[ -f "$CLIBC_CONF_DEFAULT" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_DEFAULT"
fi
if [[ -f "$CLIBC_CONF_USER" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_USER"
fi
if [[ -n "${CLIBC_CONF:-}" ]]; then
  if [[ ! -f "$CLIBC_CONF" ]]; then
    printf '[-] CLIBC_CONF points to missing file: %s\n' "$CLIBC_CONF" >&2
    exit 1
  fi
  clibc_source_conf_preserve_env "$CLIBC_CONF"
fi

# 加载模块
# shellcheck source=/dev/null
source "$CLIBC_ROOT/lib/clibc/log.sh"
source "$CLIBC_ROOT/lib/clibc/fs.sh"
source "$CLIBC_ROOT/lib/clibc/backup.sh"
source "$CLIBC_ROOT/lib/clibc/detect.sh"
source "$CLIBC_ROOT/lib/clibc/mode_d.sh"
source "$CLIBC_ROOT/lib/clibc/mode_l.sh"
source "$CLIBC_ROOT/lib/clibc/mode_ubuntu.sh"
source "$CLIBC_ROOT/lib/clibc/resolve_missing.sh"
source "$CLIBC_ROOT/lib/clibc/mode_docker.sh"
source "$CLIBC_ROOT/lib/clibc/mode_aio.sh"
source "$CLIBC_ROOT/lib/clibc/patch.sh"
source "$CLIBC_ROOT/lib/clibc/verify.sh"

clibc_usage() {
  cat <<'EOF'
Usage:
  clibc --debug <bin> <mode_or_ver> ...
  clibc -L|--list
  clibc <bin> -L|--list
  clibc <bin> <ver>                                   # AIO 模式（保留原有）
  clibc <bin> -M|--manual <libs_dir>                  # 原 D 模式
  clibc <bin> -W|--two [--auto-missing] <ld> <libc> [ext...] # 原 L 模式
  clibc <bin> -U|--ubuntu <ver|deb_url|deb_path|libc_or_ld_elf> [...] # Ubuntu 包提取并扫描
  clibc <bin> -D|--docker <dockerfile_path|libc_or_ld_elf> [context] # Dockerfile 提取并扫描

Env:
  GLIBC_AIO_DIR   # glibc-all-in-one 根目录（默认: ~/CTF_PWN/tools/glibc-all-in-one）
  CLIBC_PROXY / CLIBC_HTTPS_PROXY / CLIBC_HTTP_PROXY  # Ubuntu 模式下载代理，可覆盖系统代理
  CLIBC_UBUNTU_CACHE_DIR  # Ubuntu 包缓存目录（默认: \$GLIBC_AIO_DIR/Ubuntu_Download）
  CLIBC_DOCKER_CACHE_DIR  # Docker 库缓存目录（默认: \$GLIBC_AIO_DIR/Docker_Download）
  CLIBC_DEBUG=1  # 输出构建/下载调试信息
  CLIBC_UBUNTU_APT_IMAGE  # auto-missing apt fallback 使用的镜像（默认: ubuntu:22.04）
  CLIBC_UBUNTU_APT_CLEAN_IMAGE=1  # 若 fallback 时临时拉取镜像，结束后尝试删除
  CLIBC_CONF  # 指定额外配置文件（会覆盖默认与 ~/.config/clibc/config）
  CLIBC_TWO_AUTO_RESOLVE=1  # -W 模式自动补齐 NEEDED 缺失库

Examples:
  clibc ./pwn -M ./libs
  clibc ./pwn --manual ./libs
  clibc ./pwn -W ./ld-linux-x86-64.so.2 ./libc.so.6
  clibc ./pwn -W --auto-missing ./ld-linux-x86-64.so.2 ./libc.so.6
  clibc ./pwn -U 2.35-0ubuntu3.8
  clibc ./pwn -U ./libc.so.6
  clibc ./pwn -U https://archive.ubuntu.com/ubuntu/pool/main/g/glibc/libc6_2.35-0ubuntu3.8_amd64.deb
  clibc ./pwn -D ./libc.so.6
  clibc ./pwn -D ./Dockerfile .
EOF
}

clibc_is_list_flag() {
  local s="${1:-}"
  [[ "$s" == "-L" || "$s" == "--list" || "$s" == "-h" || "$s" == "--help" ]]
}

# 这些变量作为“模块间传递结果”的全局输出
# LD_FILE, LIBC_FILE, RPATH_DIR, SELECTED_VERSION

clibc_main() {
  if [[ $# -eq 0 ]]; then
    clibc_usage
    return 1
  fi

  if [[ "${1:-}" == "--debug" ]]; then
    export CLIBC_DEBUG=1
    shift
  fi

  if clibc_is_list_flag "$1"; then
    clibc_usage
    return 0
  fi

  if [[ $# -lt 2 ]]; then
    clibc_usage
    return 1
  fi

  local binary="$1"
  local mode_or_ver="$2"
  shift 2

  if [[ "$mode_or_ver" == "--debug" ]]; then
    export CLIBC_DEBUG=1
    [[ $# -gt 0 ]] || clibc_die "--debug requires a mode/version after it"
    mode_or_ver="$1"
    shift
  fi

  if clibc_is_list_flag "$mode_or_ver"; then
    clibc_usage
    return 0
  fi

  if [[ "$mode_or_ver" == "D" || "$mode_or_ver" == "L" ]]; then
    clibc_die "Legacy mode '$mode_or_ver' removed. Use --manual/-M or --two/-W."
  fi

  clibc_require_cmd file patchelf ldd realpath find grep head cp ln rm mkdir
  clibc_ensure_elf "$binary"

  clibc_backup_restore "$binary"

  if [[ ! -x "$binary" ]]; then
    clibc_warn "Target is not executable; adding +x for ldd/check flows: $binary"
    chmod +x -- "$binary" || clibc_die "Failed to set executable bit: $binary"
  fi

  local arch_dir default_ld deb_arch
  clibc_detect_arch "$binary" arch_dir default_ld
  case "$arch_dir" in
    amd64 | i386) deb_arch="$arch_dir" ;;
    *) deb_arch="$arch_dir" ;;
  esac

  local binary_real binary_dir local_libs
  binary_real="$(clibc_realpath "$binary")"
  binary_dir="$(dirname -- "$binary_real")"
  local_libs="$binary_dir/libs"
  mkdir -p -- "$local_libs"
  clibc_debug "binary=$binary_real"
  clibc_debug "mode_or_ver=$mode_or_ver"
  clibc_debug "local_libs=$local_libs"

  # 清空“输出”
  LD_FILE=""
  LIBC_FILE=""
  RPATH_DIR=""
  SELECTED_VERSION=""
  local mode_kind=""

  case "$mode_or_ver" in
    -M|--manual)
      [[ $# -eq 1 ]] || clibc_die "--manual/-M requires exactly one argument: <libs_dir>"
      clibc_mode_d "$local_libs" "$1"
      mode_kind="manual"
      ;;
    -W|--two)
      local two_auto_resolve="${CLIBC_TWO_AUTO_RESOLVE:-0}"
      while [[ $# -gt 0 ]]; do
        case "$1" in
          --auto-missing|--resolve-missing)
            two_auto_resolve="1"
            shift
            ;;
          --no-auto-missing)
            two_auto_resolve="0"
            shift
            ;;
          --)
            shift
            break
            ;;
          *)
            break
            ;;
        esac
      done

      [[ $# -ge 2 ]] || clibc_die "--two/-W requires <ld> <libc> [ext...]"
      clibc_mode_l "$local_libs" "$@"
      if [[ "$two_auto_resolve" == "1" ]]; then
        clibc_mode_two_resolve_missing "$binary" "$local_libs" "$LIBC_FILE" "$deb_arch"
      fi
      mode_kind="two"
      ;;
    -U|--ubuntu)
      [[ $# -ge 1 ]] || clibc_die "--ubuntu/-U requires <ver|deb_url|deb_path|libc_or_ld_elf> [...]"
      clibc_mode_ubuntu "$local_libs" "$deb_arch" "$@"
      mode_kind="ubuntu"
      ;;
    -D|--docker)
      [[ $# -ge 1 && $# -le 2 ]] || clibc_die "--docker/-D requires <dockerfile_path|libc_or_ld_elf> [context]"
      clibc_mode_docker "$local_libs" "$1" "${2:-}"
      mode_kind="docker"
      ;;
    --*|-*)
      clibc_die "Unknown option: $mode_or_ver (use --list to view all commands)"
      ;;
    *)
      local ver="$mode_or_ver"
      clibc_mode_aio "$arch_dir" "$default_ld" "$ver"
      mode_kind="aio"
      ;;
  esac

  [[ -n "$LD_FILE" && -n "$LIBC_FILE" && -n "$RPATH_DIR" ]] || {
    clibc_die "Could not resolve ld/libc/rpath (ld='$LD_FILE', libc='$LIBC_FILE', rpath='$RPATH_DIR')"
  }
  [[ -f "$LD_FILE" ]] || clibc_die "Resolved ld is not a file: $LD_FILE"
  [[ -e "$LIBC_FILE" ]] || clibc_die "Resolved libc does not exist: $LIBC_FILE"
  if [[ "$RPATH_DIR" != \$ORIGIN/* ]]; then
    [[ -d "$RPATH_DIR" ]] || clibc_die "Resolved rpath directory does not exist: $RPATH_DIR"
  fi

  clibc_patch_binary "$binary" "$LD_FILE" "$RPATH_DIR"
  clibc_warn_needed_path_entries "$binary"

  if [[ "$mode_kind" != "aio" ]]; then
    clibc_fix_libc_symlink "$local_libs" "$LIBC_FILE"
    clibc_fix_needed_soname_links "$binary" "$local_libs"
  fi

  clibc_verify_ldd "$binary" "$SELECTED_VERSION"
}
