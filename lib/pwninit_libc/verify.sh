#!/usr/bin/env bash
set -euo pipefail

clibc_verify_interpreter_access() {
  local bin="$1"
  local interp=""
  local dir=""

  command -v patchelf >/dev/null 2>&1 || return 0
  interp="$(patchelf --print-interpreter "$bin" 2>/dev/null || true)"
  [[ -n "$interp" ]] || return 0

  if [[ ! -e "$interp" ]]; then
    clibc_warn "解释器不存在: $interp"
    return 1
  fi
  if [[ ! -f "$interp" ]]; then
    clibc_warn "解释器不是普通文件: $interp"
    return 1
  fi
  if [[ ! -r "$interp" ]]; then
    clibc_warn "解释器不可读: $interp"
    return 1
  fi
  if [[ ! -x "$interp" ]]; then
    clibc_warn "解释器没有执行权限: $interp"
    clibc_warn "可尝试执行: chmod +x '$interp'"
    return 1
  fi

  dir="$(dirname -- "$interp")"
  if [[ ! -x "$dir" ]]; then
    clibc_warn "解释器所在目录不可进入: $dir"
    clibc_warn "可尝试执行: chmod +x '$dir'"
    return 1
  fi

  return 0
}

clibc_warn_noexec_mount() {
  local path="$1"
  local opts=""

  command -v findmnt >/dev/null 2>&1 || return 0
  opts="$(findmnt -no OPTIONS -T "$path" 2>/dev/null || true)"
  if [[ ",$opts," == *,noexec,* ]]; then
    clibc_warn "当前文件系统以 noexec 挂载，禁止直接执行: $path"
    clibc_warn "请把题目移动到允许执行的目录，或重新挂载时去掉 noexec。"
  fi
}

clibc_verify_exec_probe() {
  local bin="$1"
  local probe="${CLIBC_EXEC_PROBE:-1}"
  local timeout_bin=""
  local err_file=""
  local status=0
  local out=""
  local run_bin="$bin"

  case "$probe" in
    1|true|TRUE|yes|YES|on|ON) ;;
    *) return 0 ;;
  esac

  if command -v timeout >/dev/null 2>&1; then
    timeout_bin="$(command -v timeout)"
  else
    clibc_debug "未找到 timeout，跳过执行探针"
    return 0
  fi

  if [[ "$run_bin" != */* ]]; then
    run_bin="./$run_bin"
  fi

  err_file="$(mktemp /tmp/pwninit-exec-probe.XXXXXX)"
  set +e
  (
    "$timeout_bin" 2s "$run_bin" </dev/null >/dev/null 2>"$err_file"
  ) 2>>"$err_file"
  status=$?
  set -e
  out="$(cat -- "$err_file" 2>/dev/null || true)"
  rm -f -- "$err_file"

  case "$status" in
    0)
      clibc_debug "执行探针通过。"
      ;;
    124)
      clibc_debug "执行探针超时；程序可以启动，但没有在 2 秒内退出。"
      ;;
    126)
      clibc_warn "执行探针失败：权限不足: $run_bin"
      [[ -n "$out" ]] && printf '%s\n' "$out" >&2
      clibc_warn "请检查目标文件、解释器权限，以及文件系统是否以 noexec 挂载。"
      clibc_warn_noexec_mount "$run_bin"
      return 1
      ;;
    127)
      clibc_warn "执行探针失败：命令或解释器不存在: $run_bin"
      [[ -n "$out" ]] && printf '%s\n' "$out" >&2
      return 1
      ;;
    132|133|134|135|136|137|138|139)
      clibc_warn "执行探针发现程序异常退出（退出码 $status）: $run_bin"
      [[ -n "$out" ]] && printf '%s\n' "$out" >&2
      clibc_warn "这通常表示程序自身崩溃或 libc/依赖不匹配；如题目本来会崩溃，可用 PWNINIT_EXEC_PROBE=0 关闭探针。"
      return 1
      ;;
    *)
      clibc_warn "执行探针退出码为 $status；patch 可能成功，但程序启动后非正常退出。"
      clibc_warn "如题目本来会立即退出非 0，可用 PWNINIT_EXEC_PROBE=0 关闭探针。"
      return 1
      ;;
  esac

  return 0
}

clibc_verify_ldd() {
  local bin="$1"
  local sel="${2:-}"
  local out
  local failed=0

  clibc_verify_interpreter_access "$bin" || failed=1

  if ! out="$(ldd "$bin" 2>&1)"; then
    clibc_warn "ldd 检查失败: $bin；patch 后的文件可能仍可通过手动 loader 方式运行。"
    printf '%s\n' "$out" >&2
    return 1
  fi

  if grep -q "not found" <<<"$out"; then
    clibc_warn "仍有依赖库缺失:"
    grep "not found" <<<"$out" || true
    return 1
  fi

  clibc_verify_exec_probe "$bin" || failed=1
  if [[ "$failed" -ne 0 ]]; then
    clibc_warn "patch 已完成，但运行时验证发现问题。"
    return 1
  fi

  clibc_log "成功：patch 完成${sel:+，模式/来源: $sel}"
}

clibc_doctor_runtime() {
  local bin="$1"
  local interp=""
  local rpath=""
  local opts=""
  local ldd_out=""
  local ok=0

  [[ -n "$bin" ]] || clibc_die "doctor 需要一个二进制文件路径"
  clibc_ensure_elf "$bin"

  clibc_log "诊断目标: $bin"
  clibc_log "工具根目录: ${PWNINIT_ROOT:-${CLIBC_ROOT:-未知}}"
  if command -v pwninit >/dev/null 2>&1; then
    clibc_log "PATH 中的 pwninit: $(command -v pwninit)"
    clibc_log "pwninit 实际指向: $(readlink -f -- "$(command -v pwninit)" 2>/dev/null || true)"
  fi

  if command -v patchelf >/dev/null 2>&1; then
    interp="$(patchelf --print-interpreter "$bin" 2>/dev/null || true)"
    rpath="$(patchelf --print-rpath "$bin" 2>/dev/null || true)"
    clibc_log "解释器: ${interp:-<无>}"
    clibc_log "RPATH: ${rpath:-<空>}"
  else
    clibc_warn "未找到 patchelf，无法检查解释器和 RPATH"
  fi

  if command -v findmnt >/dev/null 2>&1; then
    opts="$(findmnt -no OPTIONS -T "$bin" 2>/dev/null || true)"
    clibc_log "挂载选项: ${opts:-<未知>}"
    clibc_warn_noexec_mount "$bin"
  fi

  if [[ -n "$interp" ]]; then
    if [[ -e "$interp" ]]; then
      ls -ld -- "$(dirname -- "$interp")" "$interp" 2>/dev/null || true
    fi
    clibc_verify_interpreter_access "$bin" || ok=1
  fi

  if ldd_out="$(ldd "$bin" 2>&1)"; then
    printf '%s\n' "$ldd_out"
    if grep -q "not found" <<<"$ldd_out"; then
      clibc_warn "ldd 报告存在缺失依赖。"
      ok=1
    fi
  else
    clibc_warn "ldd 检查失败:"
    printf '%s\n' "$ldd_out" >&2
    ok=1
  fi

  clibc_verify_exec_probe "$bin" || ok=1
  if [[ "$ok" -eq 0 ]]; then
    clibc_log "诊断结果：运行时检查通过。"
  else
    clibc_die "诊断结果：运行时检查发现问题。"
  fi
}
