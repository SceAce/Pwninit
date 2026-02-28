#!/usr/bin/env bash
set -euo pipefail

clibc_aio_collect_candidates() {
  local list_file="$1"
  local old_list_file="$2"
  local arch_dir="$3"
  local ver="$4"

  local line
  local -A seen=()

  if [[ -f "$list_file" ]]; then
    while IFS= read -r line; do
      line="${line//$'\r'/}"
      [[ -n "$line" ]] || continue
      [[ "$line" == *"$ver"* && "$line" == *"_$arch_dir" ]] || continue
      [[ ${seen["$line"]+x} ]] && continue
      seen["$line"]=1
      printf 'list\t%s\n' "$line"
    done <"$list_file"
  fi

  if [[ -f "$old_list_file" ]]; then
    while IFS= read -r line; do
      line="${line//$'\r'/}"
      [[ -n "$line" ]] || continue
      [[ "$line" == *"$ver"* && "$line" == *"_$arch_dir" ]] || continue
      [[ ${seen["$line"]+x} ]] && continue
      seen["$line"]=1
      printf 'old_list\t%s\n' "$line"
    done <"$old_list_file"
  fi
}

clibc_aio_pick_candidate() {
  local -n _sources_ref="$1"
  local -n _versions_ref="$2"
  local out_source_var="$3"
  local out_version_var="$4"

  local count="${#_versions_ref[@]}"
  local selection idx

  if [[ "$count" -eq 1 ]]; then
    printf -v "$out_source_var" '%s' "${_sources_ref[0]}"
    printf -v "$out_version_var" '%s' "${_versions_ref[0]}"
    return 0
  fi

  if [[ -t 0 && -t 1 ]]; then
    clibc_log "Multiple glibc versions matched:"
    for idx in "${!_versions_ref[@]}"; do
      printf '  %d) %s [%s]\n' "$((idx + 1))" "${_versions_ref[$idx]}" "${_sources_ref[$idx]}"
    done
    while true; do
      read -r -p "Select (1-${count}): " selection || true
      if [[ "$selection" =~ ^[0-9]+$ ]] && (( selection >= 1 && selection <= count )); then
        break
      fi
      clibc_warn "Invalid selection: '$selection'"
    done
    selection=$((selection - 1))
  else
    selection=0
    clibc_warn "Multiple versions matched in non-interactive mode, auto-select first: ${_versions_ref[0]}"
  fi

  printf -v "$out_source_var" '%s' "${_sources_ref[$selection]}"
  printf -v "$out_version_var" '%s' "${_versions_ref[$selection]}"
}

clibc_mode_aio() {
  local arch_dir="$1"
  local default_ld="$2"
  local ver="$3"

  local aio="${GLIBC_AIO_DIR:-$HOME/CTF_PWN/tools/glibc-all-in-one}"
  local libs_dir="$aio/libs"
  local list_file="$aio/list"
  local old_list_file="$aio/old_list"
  local use_old_list=0 source_kind=""
  local -a candidates=()
  local -a candidate_sources=()
  local -a candidate_versions=()
  local item

  [[ -d "$aio" ]] || clibc_die "AIO directory not found: $aio"
  [[ -f "$list_file" || -f "$old_list_file" ]] || clibc_die "AIO lists not found: list='$list_file' old_list='$old_list_file'"

  mapfile -t candidates < <(clibc_aio_collect_candidates "$list_file" "$old_list_file" "$arch_dir" "$ver")
  [[ "${#candidates[@]}" -gt 0 ]] || clibc_die "Version '$ver' ($arch_dir) not found in glibc-all-in-one list"

  for item in "${candidates[@]}"; do
    candidate_sources+=("${item%%$'\t'*}")
    candidate_versions+=("${item#*$'\t'}")
  done

  clibc_aio_pick_candidate candidate_sources candidate_versions source_kind SELECTED_VERSION
  [[ "$source_kind" == "old_list" ]] && use_old_list=1

  [[ -n "$SELECTED_VERSION" ]] || clibc_die "Version '$ver' ($arch_dir) not found in glibc-all-in-one list"

  RPATH_DIR="$libs_dir/$SELECTED_VERSION"
  LD_FILE="$RPATH_DIR/$default_ld"
  LIBC_FILE="$RPATH_DIR/libc.so.6"

  if [[ ! -d "$RPATH_DIR" ]]; then
    local downloader="$aio/download"
    if [[ "$use_old_list" -eq 1 ]]; then
      if [[ -x "$aio/old_download" ]]; then
        downloader="$aio/old_download"
      elif [[ -x "$aio/download_old" ]]; then
        downloader="$aio/download_old"
      else
        clibc_warn "old_list matched but old_download not found, fallback to download"
      fi
    fi

    [[ -x "$downloader" ]] || clibc_die "AIO download helper not executable: $downloader"
    clibc_log "Downloading $SELECTED_VERSION ..."
    (cd "$aio" && "./$(basename -- "$downloader")" "$SELECTED_VERSION")
  fi

  [[ -f "$LD_FILE" && -f "$LIBC_FILE" ]] || clibc_die "AIO missing files: ld='$LD_FILE' libc='$LIBC_FILE'"
}
