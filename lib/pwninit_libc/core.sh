#!/usr/bin/env bash
set -euo pipefail

# 项目根从入口传入；也允许外部覆写（比如安装后）
: "${CLIBC_ROOT:=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)}"

CLIBC_ORIG_GLIBC_AIO_SET=0
CLIBC_ORIG_UBUNTU_CACHE_SET=0
CLIBC_ORIG_DOCKER_CACHE_SET=0
CLIBC_ORIG_PROXY_SET=0
CLIBC_ORIG_HTTPS_PROXY_SET=0
CLIBC_ORIG_HTTP_PROXY_SET=0
CLIBC_ORIG_DEBUG_SET=0
CLIBC_ORIG_UBUNTU_MAIN_POOL_SET=0
CLIBC_ORIG_UBUNTU_DDEB_POOL_SET=0

[[ ${GLIBC_AIO_DIR+x} || ${PWNINIT_GLIBC_AIO_DIR+x} ]] && CLIBC_ORIG_GLIBC_AIO_SET=1
[[ ${CLIBC_UBUNTU_CACHE_DIR+x} || ${PWNINIT_UBUNTU_CACHE_DIR+x} ]] && CLIBC_ORIG_UBUNTU_CACHE_SET=1
[[ ${CLIBC_DOCKER_CACHE_DIR+x} || ${PWNINIT_DOCKER_CACHE_DIR+x} ]] && CLIBC_ORIG_DOCKER_CACHE_SET=1
[[ ${CLIBC_PROXY+x} || ${PWNINIT_PROXY+x} ]] && CLIBC_ORIG_PROXY_SET=1
[[ ${CLIBC_HTTPS_PROXY+x} || ${PWNINIT_HTTPS_PROXY+x} ]] && CLIBC_ORIG_HTTPS_PROXY_SET=1
[[ ${CLIBC_HTTP_PROXY+x} || ${PWNINIT_HTTP_PROXY+x} ]] && CLIBC_ORIG_HTTP_PROXY_SET=1
[[ ${CLIBC_DEBUG+x} || ${PWNINIT_DEBUG+x} ]] && CLIBC_ORIG_DEBUG_SET=1
[[ ${CLIBC_UBUNTU_MAIN_POOL_URL+x} || ${PWNINIT_UBUNTU_MAIN_POOL_URL+x} ]] && CLIBC_ORIG_UBUNTU_MAIN_POOL_SET=1
[[ ${CLIBC_UBUNTU_DDEB_POOL_URL+x} || ${PWNINIT_UBUNTU_DDEB_POOL_URL+x} ]] && CLIBC_ORIG_UBUNTU_DDEB_POOL_SET=1

[[ -z "${GLIBC_AIO_DIR:-}" && -n "${PWNINIT_GLIBC_AIO_DIR:-}" ]] && GLIBC_AIO_DIR="$PWNINIT_GLIBC_AIO_DIR"
[[ -z "${CLIBC_UBUNTU_CACHE_DIR:-}" && -n "${PWNINIT_UBUNTU_CACHE_DIR:-}" ]] && CLIBC_UBUNTU_CACHE_DIR="$PWNINIT_UBUNTU_CACHE_DIR"
[[ -z "${CLIBC_DOCKER_CACHE_DIR:-}" && -n "${PWNINIT_DOCKER_CACHE_DIR:-}" ]] && CLIBC_DOCKER_CACHE_DIR="$PWNINIT_DOCKER_CACHE_DIR"
[[ -z "${CLIBC_PROXY:-}" && -n "${PWNINIT_PROXY:-}" ]] && CLIBC_PROXY="$PWNINIT_PROXY"
[[ -z "${CLIBC_HTTPS_PROXY:-}" && -n "${PWNINIT_HTTPS_PROXY:-}" ]] && CLIBC_HTTPS_PROXY="$PWNINIT_HTTPS_PROXY"
[[ -z "${CLIBC_HTTP_PROXY:-}" && -n "${PWNINIT_HTTP_PROXY:-}" ]] && CLIBC_HTTP_PROXY="$PWNINIT_HTTP_PROXY"
[[ -z "${CLIBC_DEBUG:-}" && -n "${PWNINIT_DEBUG:-}" ]] && CLIBC_DEBUG="$PWNINIT_DEBUG"
[[ -z "${CLIBC_UBUNTU_MAIN_POOL_URL:-}" && -n "${PWNINIT_UBUNTU_MAIN_POOL_URL:-}" ]] && CLIBC_UBUNTU_MAIN_POOL_URL="$PWNINIT_UBUNTU_MAIN_POOL_URL"
[[ -z "${CLIBC_UBUNTU_DDEB_POOL_URL:-}" && -n "${PWNINIT_UBUNTU_DDEB_POOL_URL:-}" ]] && CLIBC_UBUNTU_DDEB_POOL_URL="$PWNINIT_UBUNTU_DDEB_POOL_URL"
[[ -z "${CLIBC_TWO_AUTO_RESOLVE:-}" && -n "${PWNINIT_TWO_AUTO_RESOLVE:-}" ]] && CLIBC_TWO_AUTO_RESOLVE="$PWNINIT_TWO_AUTO_RESOLVE"
[[ -z "${CLIBC_UBUNTU_APT_IMAGE:-}" && -n "${PWNINIT_UBUNTU_APT_IMAGE:-}" ]] && CLIBC_UBUNTU_APT_IMAGE="$PWNINIT_UBUNTU_APT_IMAGE"
[[ -z "${CLIBC_UBUNTU_APT_CLEAN_IMAGE:-}" && -n "${PWNINIT_UBUNTU_APT_CLEAN_IMAGE:-}" ]] && CLIBC_UBUNTU_APT_CLEAN_IMAGE="$PWNINIT_UBUNTU_APT_CLEAN_IMAGE"
[[ -z "${CLIBC_EXEC_PROBE:-}" && -n "${PWNINIT_EXEC_PROBE:-}" ]] && CLIBC_EXEC_PROBE="$PWNINIT_EXEC_PROBE"

clibc_conf_unquote_value() {
  local v="$1"
  v="${v#"${v%%[![:space:]]*}"}"
  v="${v%"${v##*[![:space:]]}"}"
  if [[ "$v" == \"*\" && "$v" == *\" ]]; then
    v="${v:1:${#v}-2}"
  elif [[ "$v" == \'*\' && "$v" == *\' ]]; then
    v="${v:1:${#v}-2}"
  fi
  v="${v//\\ / }"
  printf '%s\n' "$v"
}

clibc_conf_assign() {
  local key="$1"
  local val="$2"
  case "$key" in
    GLIBC_AIO_DIR|PWNINIT_GLIBC_AIO_DIR)
      [[ "$CLIBC_ORIG_GLIBC_AIO_SET" -eq 1 ]] || GLIBC_AIO_DIR="$val"
      ;;
    CLIBC_UBUNTU_CACHE_DIR|PWNINIT_UBUNTU_CACHE_DIR)
      [[ "$CLIBC_ORIG_UBUNTU_CACHE_SET" -eq 1 ]] || CLIBC_UBUNTU_CACHE_DIR="$val"
      ;;
    CLIBC_DOCKER_CACHE_DIR|PWNINIT_DOCKER_CACHE_DIR)
      [[ "$CLIBC_ORIG_DOCKER_CACHE_SET" -eq 1 ]] || CLIBC_DOCKER_CACHE_DIR="$val"
      ;;
    CLIBC_PROXY|PWNINIT_PROXY)
      [[ "$CLIBC_ORIG_PROXY_SET" -eq 1 ]] || CLIBC_PROXY="$val"
      ;;
    CLIBC_HTTPS_PROXY|PWNINIT_HTTPS_PROXY)
      [[ "$CLIBC_ORIG_HTTPS_PROXY_SET" -eq 1 ]] || CLIBC_HTTPS_PROXY="$val"
      ;;
    CLIBC_HTTP_PROXY|PWNINIT_HTTP_PROXY)
      [[ "$CLIBC_ORIG_HTTP_PROXY_SET" -eq 1 ]] || CLIBC_HTTP_PROXY="$val"
      ;;
    CLIBC_DEBUG|PWNINIT_DEBUG)
      [[ "$CLIBC_ORIG_DEBUG_SET" -eq 1 ]] || CLIBC_DEBUG="$val"
      ;;
    CLIBC_UBUNTU_MAIN_POOL_URL|PWNINIT_UBUNTU_MAIN_POOL_URL)
      [[ "$CLIBC_ORIG_UBUNTU_MAIN_POOL_SET" -eq 1 ]] || CLIBC_UBUNTU_MAIN_POOL_URL="$val"
      ;;
    CLIBC_UBUNTU_DDEB_POOL_URL|PWNINIT_UBUNTU_DDEB_POOL_URL)
      [[ "$CLIBC_ORIG_UBUNTU_DDEB_POOL_SET" -eq 1 ]] || CLIBC_UBUNTU_DDEB_POOL_URL="$val"
      ;;
    CLIBC_TWO_AUTO_RESOLVE|PWNINIT_TWO_AUTO_RESOLVE)
      CLIBC_TWO_AUTO_RESOLVE="$val"
      ;;
    CLIBC_UBUNTU_APT_IMAGE|PWNINIT_UBUNTU_APT_IMAGE)
      CLIBC_UBUNTU_APT_IMAGE="$val"
      ;;
    CLIBC_UBUNTU_APT_CLEAN_IMAGE|PWNINIT_UBUNTU_APT_CLEAN_IMAGE)
      CLIBC_UBUNTU_APT_CLEAN_IMAGE="$val"
      ;;
    CLIBC_EXEC_PROBE|PWNINIT_EXEC_PROBE)
      CLIBC_EXEC_PROBE="$val"
      ;;
    ""|\#*)
      ;;
    *)
      ;;
  esac
}

clibc_source_conf_preserve_env() {
  local file="$1"
  [[ -f "$file" ]] || return 0
  local line key val

  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line//$'\r'/}"
    line="${line#"${line%%[![:space:]]*}"}"
    [[ -z "$line" || "$line" == \#* ]] && continue
    [[ "$line" == *"="* ]] || continue
    key="${line%%=*}"
    val="${line#*=}"
    key="${key#"${key%%[![:space:]]*}"}"
    key="${key%"${key##*[![:space:]]}"}"
    [[ "$key" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || continue
    val="$(clibc_conf_unquote_value "$val")"
    clibc_conf_assign "$key" "$val"
  done <"$file"
}

# 可选配置（优先级：default < legacy < user < PWNINIT_CONF/CLIBC_CONF）
CLIBC_CONF_DEFAULT="$CLIBC_ROOT/etc/pwninit.conf"
CLIBC_CONF_DEFAULT_LEGACY="$CLIBC_ROOT/etc/clibc.conf"
CLIBC_CONF_USER_LEGACY="${XDG_CONFIG_HOME:-$HOME/.config}/clibc/config"
CLIBC_CONF_USER="${XDG_CONFIG_HOME:-$HOME/.config}/pwninit/config"
if [[ -f "$CLIBC_CONF_DEFAULT" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_DEFAULT"
fi
if [[ -f "$CLIBC_CONF_DEFAULT_LEGACY" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_DEFAULT_LEGACY"
fi
if [[ -f "$CLIBC_CONF_USER_LEGACY" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_USER_LEGACY"
fi
if [[ -f "$CLIBC_CONF_USER" ]]; then
  clibc_source_conf_preserve_env "$CLIBC_CONF_USER"
fi
if [[ -n "${PWNINIT_CONF:-}" ]]; then
  if [[ ! -f "$PWNINIT_CONF" ]]; then
    printf '[-] PWNINIT_CONF 指向的配置文件不存在: %s\n' "$PWNINIT_CONF" >&2
    exit 1
  fi
  clibc_source_conf_preserve_env "$PWNINIT_CONF"
fi
if [[ -n "${CLIBC_CONF:-}" ]]; then
  if [[ ! -f "$CLIBC_CONF" ]]; then
    printf '[-] CLIBC_CONF 指向的配置文件不存在: %s\n' "$CLIBC_CONF" >&2
    exit 1
  fi
  clibc_source_conf_preserve_env "$CLIBC_CONF"
fi

# 加载模块
# shellcheck source=/dev/null
source "$CLIBC_ROOT/lib/pwninit_libc/log.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/fs.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/backup.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/detect.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/mode_d.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/mode_l.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/mode_ubuntu.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/resolve_missing.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/mode_docker.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/mode_aio.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/patch.sh"
source "$CLIBC_ROOT/lib/pwninit_libc/verify.sh"

clibc_usage() {
  cat <<'EOF'
用法:
  pwninit --only-libc <bin> <mode_or_ver> ...
  pwninit <bin> <mode_or_ver> ...

libc 参数:
  -L|--list
  <bin> -L|--list
  <bin> --libc <libc_file> [--libc-index N]           # 只给 libc，自动从 glibc-all-in-one 查找 ld
  <bin> <libc_file> [--libc-index N]                  # 同上，自动识别本地 libc 文件
  <bin> --libc <libc_file> --libc-version <片段>       # 多个匹配时按版本/目录片段选择
  <bin> <ver>                                         # AIO 模式（保留原有）
  <bin> -M|--manual <libs_dir>                        # 扫描整个依赖目录
  <bin> -W|--two [--auto-missing] <ld> <libc> [ext...] # 手动指定 ld/libc
  <bin> -U|--ubuntu <ver|deb_url|deb_path|libc_or_ld_elf> [...] # Ubuntu 包提取并扫描
  <bin> -D|--docker <dockerfile_path|libc_or_ld_elf> [context] # Dockerfile 提取并扫描

环境变量:
  GLIBC_AIO_DIR   # glibc-all-in-one 根目录（默认: ~/CTF_PWN/tools/glibc-all-in-one）
  PWNINIT_PROXY / PWNINIT_HTTPS_PROXY / PWNINIT_HTTP_PROXY  # Ubuntu 模式下载代理，可覆盖系统代理
  PWNINIT_UBUNTU_CACHE_DIR  # Ubuntu 包缓存目录（默认: \$GLIBC_AIO_DIR/Ubuntu_Download）
  PWNINIT_DOCKER_CACHE_DIR  # Docker 库缓存目录（默认: \$GLIBC_AIO_DIR/Docker_Download）
  PWNINIT_DEBUG=1  # 输出构建/下载调试信息
  PWNINIT_UBUNTU_APT_IMAGE  # auto-missing apt fallback 使用的镜像（默认: ubuntu:22.04）
  PWNINIT_UBUNTU_APT_CLEAN_IMAGE=1  # 若 fallback 时临时拉取镜像，结束后尝试删除
  PWNINIT_CONF  # 指定额外配置文件（会覆盖默认与 ~/.config/pwninit/config）
  PWNINIT_TWO_AUTO_RESOLVE=1  # -W 模式自动补齐 NEEDED 缺失库
  PWNINIT_EXEC_PROBE=1  # patch 后执行 2 秒探针验证权限/解释器问题；设 0 关闭

兼容说明:
  旧的 CLIBC_* 配置名仍可读取，但新配置请使用 PWNINIT_*。

示例:
  pwninit ./pwn --libc ./libc.so.6
  pwninit ./pwn --libc ./libc.so.6 --libc-index 2
  pwninit ./pwn ./libc.so.6
  pwninit ./pwn -M ./libs
  pwninit ./pwn -W ./ld-linux-x86-64.so.2 ./libc.so.6
  pwninit ./pwn -W --auto-missing ./ld-linux-x86-64.so.2 ./libc.so.6
  pwninit ./pwn -U 2.35-0ubuntu3.8
  pwninit ./pwn -D ./Dockerfile .
EOF
}

clibc_is_list_flag() {
  local s="${1:-}"
  [[ "$s" == "-L" || "$s" == "--list" || "$s" == "-h" || "$s" == "--help" ]]
}

clibc_parse_libc_only_args() {
  local -n file_ref="$1"
  local -n choice_ref="$2"
  shift 2
  local parsed_file=""
  local parsed_choice=""

  while [[ $# -gt 0 ]]; do
    case "$1" in
      --libc-index|--index)
        shift
        [[ $# -gt 0 ]] || clibc_die "--libc-index 需要参数: <N>"
        [[ "$1" =~ ^[0-9]+$ && "$1" -ge 1 ]] || clibc_die "--libc-index 必须是从 1 开始的数字: $1"
        parsed_choice="$1"
        shift
        ;;
      --libc-version|--aio-version)
        shift
        [[ $# -gt 0 && -n "$1" ]] || clibc_die "--libc-version 需要参数: <版本或目录片段>"
        parsed_choice="$1"
        shift
        ;;
      --)
        shift
        ;;
      --*|-*)
        clibc_die "单 libc 模式未知选项: $1"
        ;;
      *)
        [[ -z "$parsed_file" ]] || clibc_die "单 libc 模式只能提供一个 libc 文件，多余参数: $1"
        parsed_file="$1"
        shift
        ;;
    esac
  done

  [[ -n "$parsed_file" ]] || clibc_die "单 libc 模式需要提供 <libc_file>"
  file_ref="$parsed_file"
  choice_ref="$parsed_choice"
}

# 这些变量作为“模块间传递结果”的全局输出
# LD_FILE, LIBC_FILE, RPATH_DIR, SELECTED_VERSION

clibc_main() {
  if [[ $# -eq 0 ]]; then
    clibc_usage
    return 1
  fi

  case "${1:-}" in
    --version)
      printf 'pwninit 内部 libc 模块根目录: %s\n' "$CLIBC_ROOT"
      return 0
      ;;
    --doctor)
      shift
      [[ $# -eq 1 ]] || clibc_die "--doctor 需要且只需要一个参数: <binary>"
      clibc_doctor_runtime "$1"
      return 0
      ;;
  esac

  if [[ "${1:-}" == "--debug" ]]; then
    export CLIBC_DEBUG=1
    export PWNINIT_DEBUG=1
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
    export PWNINIT_DEBUG=1
    [[ $# -gt 0 ]] || clibc_die "--debug 后需要继续提供模式或版本"
    mode_or_ver="$1"
    shift
  fi

  if clibc_is_list_flag "$mode_or_ver"; then
    clibc_usage
    return 0
  fi

  if [[ "$mode_or_ver" == "D" || "$mode_or_ver" == "L" ]]; then
    clibc_die "旧模式 '$mode_or_ver' 已移除，请使用 --manual/-M 或 --two/-W。"
  fi

  clibc_require_cmd file patchelf ldd realpath find grep head cp ln rm mkdir
  clibc_ensure_elf "$binary"

  clibc_backup_create "$binary" "$mode_or_ver" "$@"

  if [[ ! -x "$binary" ]]; then
    clibc_warn "目标文件没有执行权限，正在为 ldd/check 流程添加 +x: $binary"
    chmod +x -- "$binary" || clibc_die "设置可执行权限失败: $binary"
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
      [[ $# -eq 1 ]] || clibc_die "--manual/-M 需要且只需要一个参数: <libs_dir>"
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

      [[ $# -ge 2 ]] || clibc_die "--two/-W 需要参数: <ld> <libc> [ext...]"
      clibc_mode_l "$local_libs" "$@"
      if [[ "$two_auto_resolve" == "1" ]]; then
        clibc_mode_two_resolve_missing "$binary" "$local_libs" "$LIBC_FILE" "$deb_arch" "$arch_dir"
      fi
      mode_kind="two"
      ;;
    --libc|--libc-only)
      local libc_file libc_choice
      clibc_parse_libc_only_args libc_file libc_choice "$@"
      clibc_mode_libc_only "$local_libs" "$arch_dir" "$default_ld" "$libc_file" "$libc_choice"
      mode_kind="libc_only"
      ;;
    -U|--ubuntu)
      [[ $# -ge 1 ]] || clibc_die "--ubuntu/-U 需要参数: <ver|deb_url|deb_path|libc_or_ld_elf> [...]"
      clibc_mode_ubuntu "$local_libs" "$deb_arch" "$@"
      mode_kind="ubuntu"
      ;;
    -D|--docker)
      [[ $# -ge 1 && $# -le 2 ]] || clibc_die "--docker/-D 需要参数: <dockerfile_path|libc_or_ld_elf> [context]"
      clibc_mode_docker "$local_libs" "$1" "${2:-}"
      mode_kind="docker"
      ;;
    --*|-*)
      clibc_die "未知选项: $mode_or_ver（使用 --list 查看所有命令）"
      ;;
    *)
      local ver="$mode_or_ver"
      if [[ -f "$ver" ]] && clibc_is_glibc_elf_ref_file "$ver"; then
        local libc_file libc_choice
        clibc_parse_libc_only_args libc_file libc_choice "$ver" "$@"
        clibc_mode_libc_only "$local_libs" "$arch_dir" "$default_ld" "$libc_file" "$libc_choice"
        mode_kind="libc_only"
      else
        clibc_mode_aio "$arch_dir" "$default_ld" "$ver"
        mode_kind="aio"
      fi
      ;;
  esac

  [[ -n "$LD_FILE" && -n "$LIBC_FILE" && -n "$RPATH_DIR" ]] || {
    clibc_die "无法解析 ld/libc/rpath (ld='$LD_FILE', libc='$LIBC_FILE', rpath='$RPATH_DIR')"
  }
  [[ -f "$LD_FILE" ]] || clibc_die "解析出的 ld 不是普通文件: $LD_FILE"
  [[ -e "$LIBC_FILE" ]] || clibc_die "解析出的 libc 不存在: $LIBC_FILE"
  if [[ "$RPATH_DIR" != \$ORIGIN/* ]]; then
    [[ -d "$RPATH_DIR" ]] || clibc_die "解析出的 rpath 目录不存在: $RPATH_DIR"
  fi

  clibc_patch_binary "$binary" "$LD_FILE" "$RPATH_DIR"
  clibc_normalize_runtime_permissions "$binary" "$LD_FILE" "$local_libs"
  clibc_warn_needed_path_entries "$binary"

  if [[ "$mode_kind" != "aio" ]]; then
    clibc_fix_libc_symlink "$local_libs" "$LIBC_FILE"
    clibc_fix_needed_soname_links "$binary" "$local_libs"
  fi

  clibc_verify_ldd "$binary" "$SELECTED_VERSION"
}
