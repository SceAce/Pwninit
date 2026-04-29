#!/usr/bin/env bash
set -euo pipefail

: "${PWNINIT_ROOT:=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)}"
: "${CLIBC_ROOT:=$PWNINIT_ROOT}"

# shellcheck source=/dev/null
source "$PWNINIT_ROOT/lib/pwninit_libc/core.sh"

PWNINIT_BLUE='\033[0;34m'
PWNINIT_GREEN='\033[0;32m'
PWNINIT_YELLOW='\033[1;33m'
PWNINIT_RED='\033[0;31m'
PWNINIT_NC='\033[0m'

pwninit_info() { printf "${PWNINIT_BLUE}[*] %s${PWNINIT_NC}\n" "$*"; }
pwninit_ok() { printf "${PWNINIT_GREEN}[+] %s${PWNINIT_NC}\n" "$*"; }
pwninit_warn() { printf "${PWNINIT_YELLOW}[!] %s${PWNINIT_NC}\n" "$*" >&2; }
pwninit_die() {
  printf "${PWNINIT_RED}[-] %s${PWNINIT_NC}\n" "$*" >&2
  exit 1
}

pwninit_usage() {
  cat <<'EOF'
用法:
  pwninit --version
  pwninit --doctor <binary>
  pwninit --restore <binary>
  pwninit --list-backups <binary>
  pwninit [options] <binary> [libc_args...]

选项:
  --version          显示当前实际使用的脚本路径
  --doctor <binary> 诊断已经 patch 的二进制为什么不能运行
  --restore <binary> 从最近一次备份恢复二进制
  --list-backups <binary> 列出该二进制的备份
  --debug            开启 libc 切换详细调试日志
  --skip-venv-check  跳过 Python 虚拟环境提示
  --skip-checksec    跳过 checksec
  --skip-exp         不生成 exp.py
  --force-exp        如果 exp.py 已存在则覆盖
  -i, --wizard       进入交互式 libc 切换向导
  --only-init        只做初始化，不执行 libc patch
  --only-libc        只执行 libc patch；不提供参数时进入交互式向导
  -h, --help         显示帮助

libc 参数:
  --libc <libc_file> [--libc-index N]             只给 libc，自动从 glibc-all-in-one 查找 ld
  <libc_file> [--libc-index N]                    同上，自动识别本地 libc 文件
  --libc-version <ver_or_dir_part>                多个匹配时按版本/目录片段选择
  -M|--manual <libs_dir>                         扫描整个依赖目录
  -W|--two [--auto-missing] <ld> <libc> [ext...] 手动指定 ld/libc，可附加其他库
  -U|--ubuntu <ver|deb_url|deb_path> [...]       从 Ubuntu 包提取依赖
  -D|--docker <dockerfile_path> [context]        从 Docker 镜像提取依赖
  <ver>                                          glibc-all-in-one 版本

示例:
  pwninit ./pwn
  pwninit --wizard ./pwn
  pwninit ./pwn --libc ./libc.so.6
  pwninit ./pwn --libc ./libc.so.6 --libc-index 2
  pwninit ./pwn ./libc.so.6
  pwninit ./pwn -U 2.39
  pwninit --skip-venv-check ./pwn -M ./libs
  pwninit --only-libc ./pwn -W --auto-missing ./ld-linux-x86-64.so.2 ./libc.so.6
  pwninit --only-libc ./pwn -W ./ld-linux-x86-64.so.2 ./libc.so.6
  pwninit --debug --only-libc ./pwn -D ./Dockerfile
EOF
}

pwninit_check_venv() {
  if [[ -n "${VIRTUAL_ENV:-}" ]]; then
    pwninit_info "Python 虚拟环境: $(basename -- "$VIRTUAL_ENV")"
    return 0
  fi
  pwninit_warn "当前不在 Python 虚拟环境中，将继续执行。"
  pwninit_warn "提示：如果你依赖虚拟环境里的 pwntools/checksec，请先激活环境。"
  return 0
}

pwninit_run_checksec() {
  local binary="$1"
  local py=""
  local checksec_bin=""
  local pwn_bin=""

  pwninit_info "checksec: $binary"
  printf '==================================\n'

  # 优先使用当前虚拟环境里的二进制，避免误用全局 pyenv 环境
  if [[ -n "${VIRTUAL_ENV:-}" && -x "${VIRTUAL_ENV}/bin/checksec" ]]; then
    checksec_bin="${VIRTUAL_ENV}/bin/checksec"
  elif command -v checksec >/dev/null 2>&1; then
    checksec_bin="$(command -v checksec)"
  fi

  if [[ -n "${VIRTUAL_ENV:-}" && -x "${VIRTUAL_ENV}/bin/pwn" ]]; then
    pwn_bin="${VIRTUAL_ENV}/bin/pwn"
  elif command -v pwn >/dev/null 2>&1; then
    pwn_bin="$(command -v pwn)"
  fi

  if [[ -n "${VIRTUAL_ENV:-}" && -x "${VIRTUAL_ENV}/bin/python3" ]]; then
    py="${VIRTUAL_ENV}/bin/python3"
  elif [[ -n "${VIRTUAL_ENV:-}" && -x "${VIRTUAL_ENV}/bin/python" ]]; then
    py="${VIRTUAL_ENV}/bin/python"
  elif command -v python3 >/dev/null 2>&1; then
    py="$(command -v python3)"
  elif command -v python >/dev/null 2>&1; then
    py="$(command -v python)"
  fi

  if [[ -n "$checksec_bin" ]]; then
    "$checksec_bin" "$binary" || pwninit_warn "checksec returned non-zero"
  elif [[ -n "$pwn_bin" ]]; then
    "$pwn_bin" checksec "$binary" || pwninit_warn "pwn checksec returned non-zero"
  else
    if [[ -n "$py" ]] && "$py" -c "import pwnlib" >/dev/null 2>&1; then
      if ! "$py" -m pwnlib.commandline.checksec "$binary"; then
        # 最后兜底：直接用 pwntools API 输出 checksec 字段
        "$py" -c 'import sys; from pwn import ELF; print(ELF(sys.argv[1]).checksec())' "$binary" ||
          pwninit_warn "Python pwntools checksec fallback returned non-zero"
      fi
    else
      pwninit_warn "未找到 checksec（已尝试虚拟环境/全局 checksec、pwn、python pwnlib）。"
    fi
  fi
  printf '==================================\n'
}

pwninit_detect_pwntools_arch() {
  local binary="$1"
  local info
  info="$(file -b -- "$binary")"
  if [[ "$info" == *"ELF 32-bit"* ]]; then
    printf '%s\n' "i386"
  elif [[ "$info" == *"ELF 64-bit"* ]]; then
    printf '%s\n' "amd64"
  else
    printf '%s\n' "amd64"
  fi
}

pwninit_generate_exp() {
  local binary="$1"
  local force="$2"
  local output="exp.py"
  local arch
  arch="$(pwninit_detect_pwntools_arch "$binary")"

  if [[ -f "$output" && "$force" -ne 1 ]]; then
    pwninit_warn "exp.py 已存在，已跳过（使用 --force-exp 可覆盖）。"
    return 0
  fi

  cat >"$output" <<EOF
#!/usr/bin/env python3
# pyright: reportWildcardImportFromLibrary=false
from pwn import *

context(os="linux", arch="${arch}", log_level="debug")
binary = "${binary}"
elf = ELF(binary)
libc = elf.libc

if args.REMOTE:
    io = remote("127.0.0.1", 8080)
else:
    io = process(binary)
    context.terminal = [os.path.expanduser('~/.local/bin/kitty-gdb')]

# fmt: off
# [+] ========== 常用函数定义 ========== [+]
s       = lambda data               : io.send(data)
sa      = lambda delim, data        : io.sendafter(str(delim), data)
sl      = lambda data               : io.sendline(data)
sla     = lambda delim, data        : io.sendlineafter(str(delim), data)
r       = lambda num=4096           : io.recv(num)
rl      = lambda                    : io.recvline()
ru      = lambda delims, drop=False : io.recvuntil(delims, drop)
itr     = lambda                    : io.interactive()
uu32    = lambda data               : u32(data.ljust(4, b'\\x00'))
uu64    = lambda data               : u64(data.ljust(8, b'\\x00'))
leak    = lambda name, addr         : log.success('{} ======== > {:#x}'.format(name, addr))
p       = lambda name,data          : print("{} ======== > {}".format(name,data))

# [+] ========== 常用泄露函数 ========== [+]
l64     = lambda                    : u64(io.recvuntil(b"\\x7f")[-6:].ljust(8, b"\\x00"))
l32     = lambda                    : u32(io.recvuntil(b"\\xf7")[-4:].ljust(4, b"\\x00"))
l64_no  = lambda                    : u64(io.recv(6).ljust(8, b'\\x00'))
# fmt: on

def bug():
  gdb.attach(io)
  pause()

def P():
  pause()

def pulsh():
  sleep(0.5)
#  [+] ========== Exploit 开始 ========== [+]
def exp():
  pass

exp()
itr()
EOF

  chmod +x -- "$output"
  pwninit_ok "已生成 exp.py"
}

pwninit_is_yes() {
  case "${1:-}" in
    y|Y|yes|YES|Yes|1|true|TRUE|on|ON) return 0 ;;
    *) return 1 ;;
  esac
}

pwninit_prompt() {
  local outvar="$1"
  local text="$2"
  local default="${3:-}"
  local __pwninit_prompt_value=""
  local read_ok=0

  if [[ -n "$default" ]]; then
    printf '%s [%s]: ' "$text" "$default" >&2
  else
    printf '%s: ' "$text" >&2
  fi

  if read -r __pwninit_prompt_value; then
    read_ok=1
  else
    __pwninit_prompt_value=""
  fi
  [[ -n "$__pwninit_prompt_value" ]] || __pwninit_prompt_value="$default"
  printf -v "$outvar" '%s' "$__pwninit_prompt_value"
  [[ "$read_ok" -eq 1 || -n "$__pwninit_prompt_value" ]]
}

pwninit_prompt_required() {
  local outvar="$1"
  local text="$2"
  local default="${3:-}"
  local input=""

  while true; do
    if ! pwninit_prompt input "$text" "$default"; then
      pwninit_die "输入已结束，无法继续读取: $text"
    fi
    if [[ -n "$input" ]]; then
      printf -v "$outvar" '%s' "$input"
      return 0
    fi
    pwninit_warn "该项不能为空。"
  done
}

pwninit_prompt_yes_no() {
  local outvar="$1"
  local text="$2"
  local default="${3:-n}"
  local input=""

  pwninit_prompt input "$text (y/n)" "$default"
  if pwninit_is_yes "$input"; then
    printf -v "$outvar" '%s' "1"
  else
    printf -v "$outvar" '%s' "0"
  fi
}

pwninit_first_glob() {
  local dir="$1"
  shift
  local p found
  for p in "$@"; do
    while IFS= read -r -d '' found; do
      printf '%s\n' "$found"
      return 0
    done < <(find "$dir" -maxdepth 1 -type f -name "$p" -print0 2>/dev/null | sort -z)
  done
  return 1
}

pwninit_binary_dir() {
  local binary="$1"
  local real
  real="$(realpath -- "$binary" 2>/dev/null || printf '%s\n' "$binary")"
  dirname -- "$real"
}

pwninit_wizard_build_args() {
  local outvar="$1"
  local -n out_ref="$outvar"
  local binary="$2"
  local binary_dir default_ld default_libc default_libs default_docker
  local choice value value2 value3 auto_missing
  local -a args=()

  binary_dir="$(pwninit_binary_dir "$binary")"
  default_ld="$(pwninit_first_glob "$binary_dir" 'ld-linux*.so*' 'ld-*.so*' 2>/dev/null || true)"
  default_libc="$(pwninit_first_glob "$binary_dir" 'libc.so.6' 'libc-*.so*' '*libc*.so*' 2>/dev/null || true)"
  default_libs=""
  [[ -d "$binary_dir/libs" ]] && default_libs="$binary_dir/libs"
  default_docker=""
  [[ -f "$binary_dir/Dockerfile" ]] && default_docker="$binary_dir/Dockerfile"

  printf '\n' >&2
  pwninit_info "libc 切换向导"
  printf '  0) 跳过 libc 切换\n' >&2
  printf '  1) 只给 libc，自动从 glibc-all-in-one 查找 ld\n' >&2
  printf '  2) 手动指定 ld + libc\n' >&2
  printf '  3) 扫描整个依赖目录\n' >&2
  printf '  4) Ubuntu 版本 / deb / libc 文件\n' >&2
  printf '  5) Dockerfile / libc 文件\n' >&2
  printf '  6) glibc-all-in-one 版本号\n' >&2
  pwninit_prompt choice "请选择模式" "0"

  case "$choice" in
    0|"")
      args=()
      ;;
    1)
      pwninit_prompt_required value "libc 文件路径" "$default_libc"
      args=(--libc "$value")
      pwninit_prompt value2 "如果有多个匹配，指定序号或版本片段；留空则自动/交互选择" ""
      if [[ -n "$value2" ]]; then
        if [[ "$value2" =~ ^[0-9]+$ ]]; then
          args+=(--libc-index "$value2")
        else
          args+=(--libc-version "$value2")
        fi
      fi
      ;;
    2)
      pwninit_prompt_required value "ld 文件路径" "$default_ld"
      pwninit_prompt_required value2 "libc 文件路径" "$default_libc"
      pwninit_prompt_yes_no auto_missing "是否自动补齐缺失依赖库" "n"
      if [[ "$auto_missing" == "1" ]]; then
        args=(-W --auto-missing "$value" "$value2")
      else
        args=(-W "$value" "$value2")
      fi
      pwninit_prompt value3 "额外库文件（多个用空格分隔，留空跳过）" ""
      if [[ -n "$value3" ]]; then
        # shellcheck disable=SC2206
        local -a extra=($value3)
        args+=("${extra[@]}")
      fi
      ;;
    3)
      pwninit_prompt_required value "依赖目录路径" "$default_libs"
      args=(-M "$value")
      ;;
    4)
      pwninit_prompt_required value "Ubuntu 版本 / deb URL / deb 路径 / libc 文件" "$default_libc"
      args=(-U "$value")
      ;;
    5)
      pwninit_prompt_required value "Dockerfile 路径 / libc 文件" "$default_docker"
      args=(-D "$value")
      pwninit_prompt value2 "Docker build context（留空使用 Dockerfile 所在目录）" ""
      [[ -z "$value2" ]] || args+=("$value2")
      ;;
    6)
      pwninit_prompt_required value "glibc-all-in-one 版本号或片段" ""
      args=("$value")
      ;;
    *)
      pwninit_die "无效选择: $choice"
      ;;
  esac

  out_ref=("${args[@]}")
}

pwninit_offer_wizard_after_init() {
  local outvar="$1"
  local -n out_ref="$outvar"
  local binary="$2"
  local answer=0

  [[ -t 0 ]] || {
    out_ref=()
    return 0
  }

  pwninit_prompt_yes_no answer "是否进入 libc 切换向导" "n"
  if [[ "$answer" == "1" ]]; then
    pwninit_wizard_build_args "$outvar" "$binary"
  else
    out_ref=()
  fi
}

pwninit_main() {
  local skip_venv_check=0
  local skip_checksec=0
  local skip_exp=0
  local force_exp=0
  local debug_mode=0
  local only_init=0
  local only_libc=0
  local wizard_mode=0
  local binary=""

  case "${1:-}" in
    --version)
      printf 'pwninit 根目录: %s\n' "$PWNINIT_ROOT"
      printf '内部 libc 模块根目录: %s\n' "$CLIBC_ROOT"
      if command -v pwninit >/dev/null 2>&1; then
        printf 'PATH 中的 pwninit: %s\n' "$(command -v pwninit)"
        printf 'pwninit 实际指向: %s\n' "$(readlink -f -- "$(command -v pwninit)" 2>/dev/null || true)"
      fi
      return 0
      ;;
    --doctor)
      shift
      [[ $# -eq 1 ]] || pwninit_die "--doctor 需要且只需要一个参数: <binary>"
      clibc_doctor_runtime "$1"
      return 0
      ;;
    --restore)
      shift
      [[ $# -eq 1 ]] || pwninit_die "--restore 需要且只需要一个参数: <binary>"
      clibc_backup_restore_latest "$1"
      return 0
      ;;
    --list-backups)
      shift
      [[ $# -eq 1 ]] || pwninit_die "--list-backups 需要且只需要一个参数: <binary>"
      clibc_backup_list "$1"
      return 0
      ;;
  esac

  while [[ $# -gt 0 ]]; do
    case "$1" in
    -h | --help)
      pwninit_usage
      return 0
      ;;
    --skip-venv-check)
      skip_venv_check=1
      shift
      ;;
    --debug)
      debug_mode=1
      shift
      ;;
    --skip-checksec)
      skip_checksec=1
      shift
      ;;
    --skip-exp)
      skip_exp=1
      shift
      ;;
    --force-exp)
      force_exp=1
      shift
      ;;
    -i | --wizard)
      wizard_mode=1
      shift
      ;;
    --only-init)
      only_init=1
      shift
      ;;
    --only-libc)
      only_libc=1
      shift
      ;;
    --)
      shift
      break
      ;;
    -*)
      pwninit_die "二进制文件参数前存在未知选项: $1"
      ;;
    *)
      binary="$1"
      shift
      break
      ;;
    esac
  done

  [[ -n "$binary" ]] || {
    pwninit_usage
    return 1
  }

  [[ "$only_init" -eq 1 && "$only_libc" -eq 1 ]] && pwninit_die "--only-init 和 --only-libc 不能同时使用。"
  [[ -f "$binary" ]] || pwninit_die "找不到二进制文件: $binary"
  if [[ "$debug_mode" -eq 1 ]]; then
    export CLIBC_DEBUG=1
    export PWNINIT_DEBUG=1
    pwninit_info "已开启调试模式 (PWNINIT_DEBUG=1)"
  fi

  local -a libc_args=("$@")
  if [[ "$only_libc" -eq 1 && "${#libc_args[@]}" -eq 0 ]]; then
    wizard_mode=1
  fi

  if [[ "$only_libc" -ne 1 ]]; then
    if [[ "$skip_venv_check" -ne 1 ]]; then
      pwninit_check_venv
    fi

    chmod +x -- "$binary"
    pwninit_ok "已设置可执行权限: $binary"

    if [[ "$skip_checksec" -ne 1 ]]; then
      pwninit_run_checksec "$binary"
    fi
    if [[ "$skip_exp" -ne 1 ]]; then
      pwninit_generate_exp "$binary" "$force_exp"
    fi
  fi

  if [[ "$only_init" -ne 1 && "$wizard_mode" -eq 1 && "${#libc_args[@]}" -eq 0 ]]; then
    pwninit_wizard_build_args libc_args "$binary"
  elif [[ "$only_init" -ne 1 && "${#libc_args[@]}" -eq 0 ]]; then
    pwninit_offer_wizard_after_init libc_args "$binary"
  fi

  if [[ "$only_init" -ne 1 && "${#libc_args[@]}" -gt 0 ]]; then
    pwninit_info "执行 libc 切换流程: ${libc_args[*]}"
    clibc_main "$binary" "${libc_args[@]}"
  elif [[ "$only_init" -eq 1 ]]; then
    pwninit_info "仅初始化模式，已跳过 libc 切换。"
  fi

  pwninit_ok "完成。"
}
