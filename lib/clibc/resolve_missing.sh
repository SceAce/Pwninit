#!/usr/bin/env bash
set -euo pipefail

clibc_cache_fetch_gz() {
  local url="$1"
  local cache_path="$2"

  if [[ -s "$cache_path" ]]; then
    clibc_debug "cache hit: $cache_path" >&2
    return 0
  fi

  mkdir -p -- "$(dirname -- "$cache_path")"
  clibc_log "Downloading index: $url" >&2
  clibc_download_file "$url" "$cache_path" >&2 || return 1
  [[ -s "$cache_path" ]] || return 1
}

clibc_glibc_series_from_libc() {
  local libc_file="$1"
  strings -a -- "$libc_file" 2>/dev/null |
    grep -Eo 'GLIBC_[0-9]+\.[0-9]+' |
    sed 's/^GLIBC_//' |
    sort -V |
    tail -n 1
}

clibc_ubuntu_suite_from_glibc_series() {
  local series="$1"
  case "$series" in
    2.31) printf '%s\n' "focal" ;;
    2.35) printf '%s\n' "jammy" ;;
    2.37) printf '%s\n' "lunar" ;;
    2.38) printf '%s\n' "mantic" ;;
    2.39) printf '%s\n' "noble" ;;
    2.40) printf '%s\n' "oracular" ;;
    2.41) printf '%s\n' "plucky" ;;
    *)
      # 兜底：新版本默认按 noble 索引找
      printf '%s\n' "noble"
      ;;
  esac
}

clibc_is_glibc_baselib() {
  local so="$1"
  case "$so" in
    libc.so.6|ld-linux*.so.*|libpthread.so.0|libdl.so.2|librt.so.1|libm.so.6|libresolv.so.2|libutil.so.1|libnsl.so.1|libnss_*.so.*)
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

clibc_binary_needed_libs() {
  local bin="$1"
  readelf -d -- "$bin" 2>/dev/null |
    awk -F'[][]' '/NEEDED/ {print $2}' |
    sort -u
}

clibc_binary_runtime_libs_from_ldd() {
  local bin="$1"
  local out
  out="$(ldd "$bin" 2>&1 || true)"
  if clibc_is_debug; then
    clibc_debug "ldd scan output:" >&2
    while IFS= read -r line; do
      clibc_debug "ldd> $line" >&2
    done <<<"$out"
  fi

  {
    # normal ldd lines: libxxx.so => /path/libxxx.so (...)
    awk '/=>/ {print $1}' <<<"$out" | sed 's/[[:space:]]*$//'
    # version mismatch lines: required by /path/libxxx.so
    grep -Eo 'required by /[^ )]+' <<<"$out" | awk '{print $3}' | xargs -r -n1 basename
  } | grep -E '^lib[^[:space:]]+\.so([.0-9]+)?$' | sort -u
}

clibc_collect_candidate_libs() {
  local bin="$1"
  local -A seen=()
  local so

  while IFS= read -r so; do
    [[ -n "$so" ]] || continue
    [[ "$so" =~ ^lib[^[:space:]]+\.so([.0-9]+)?$ ]] || continue
    seen["$so"]=1
  done < <(clibc_binary_needed_libs "$bin")

  while IFS= read -r so; do
    [[ -n "$so" ]] || continue
    [[ "$so" =~ ^lib[^[:space:]]+\.so([.0-9]+)?$ ]] || continue
    seen["$so"]=1
  done < <(clibc_binary_runtime_libs_from_ldd "$bin")

  for so in "${!seen[@]}"; do
    printf '%s\n' "$so"
  done | sort -u
}

clibc_local_has_soname() {
  local local_libs="$1"
  local soname="$2"
  find "$local_libs" -type f -name "$soname" -print -quit 2>/dev/null | grep -q .
}

clibc_ubuntu_find_pkg_for_soname() {
  local suite="$1"
  local deb_arch="$2"
  local soname="$3"
  local cache_root="$4"

  local -a pockets=("$suite" "${suite}-updates")
  local -a components=("main" "universe" "multiverse" "restricted")

  local pocket component url gz line pkg_field pkg
  for pocket in "${pockets[@]}"; do
    for component in "${components[@]}"; do
      url="https://archive.ubuntu.com/ubuntu/dists/${pocket}/${component}/Contents-${deb_arch}.gz"
      gz="$cache_root/index/contents_${pocket}_${component}_${deb_arch}.gz"
      clibc_cache_fetch_gz "$url" "$gz" || continue

      line="$(gzip -cd -- "$gz" 2>/dev/null | grep -E "(/|^)${soname}[[:space:]]" | head -n 1 || true)"
      [[ -n "$line" ]] || continue

      pkg_field="$(awk '{print $2}' <<<"$line")"
      pkg="${pkg_field%%,*}"
      pkg="${pkg##*/}"
      [[ -n "$pkg" ]] || continue
      printf '%s\t%s\t%s\n' "$pocket" "$component" "$pkg"
      return 0
    done
  done

  return 1
}

clibc_ubuntu_find_pkg_filename() {
  local pocket="$1"
  local component="$2"
  local deb_arch="$3"
  local pkg="$4"
  local cache_root="$5"

  local url gz
  url="https://archive.ubuntu.com/ubuntu/dists/${pocket}/${component}/binary-${deb_arch}/Packages.gz"
  gz="$cache_root/index/packages_${pocket}_${component}_${deb_arch}.gz"
  clibc_cache_fetch_gz "$url" "$gz" || return 1

  gzip -cd -- "$gz" 2>/dev/null | awk -v pkg="$pkg" -v arch="$deb_arch" '
    BEGIN { RS=""; FS="\n" }
    {
      p=""; a=""; f=""
      for (i=1; i<=NF; i++) {
        if ($i ~ /^Package: /) p=substr($i,10)
        else if ($i ~ /^Architecture: /) a=substr($i,15)
        else if ($i ~ /^Filename: /) f=substr($i,11)
      }
      if (p == pkg && (a == arch || a == "all") && f != "") {
        print f
        exit
      }
    }
  '
}

clibc_ubuntu_find_pkg_filename_by_pkg() {
  local suite="$1"
  local deb_arch="$2"
  local pkg="$3"
  local cache_root="$4"

  local -a pockets=("$suite" "${suite}-updates")
  local -a components=("main" "universe" "multiverse" "restricted")
  local pocket component filename

  for pocket in "${pockets[@]}"; do
    for component in "${components[@]}"; do
      filename="$(clibc_ubuntu_find_pkg_filename "$pocket" "$component" "$deb_arch" "$pkg" "$cache_root" || true)"
      if [[ -n "$filename" ]]; then
        printf '%s\t%s\t%s\n' "$pocket" "$component" "$filename"
        return 0
      fi
    done
  done

  return 1
}

clibc_ubuntu_guess_pkg_candidates_from_soname() {
  local soname="$1"
  local base abi
  local -A seen=()

  if [[ "$soname" =~ ^(lib[^/]+)\.so\.([0-9]+)$ ]]; then
    base="${BASH_REMATCH[1]}"
    abi="${BASH_REMATCH[2]}"
    seen["${base}${abi}"]=1
    seen["${base}-${abi}"]=1
  elif [[ "$soname" =~ ^(lib[^/]+)\.so$ ]]; then
    base="${BASH_REMATCH[1]}"
    seen["$base"]=1
  fi

  local pkg
  for pkg in "${!seen[@]}"; do
    printf '%s\n' "$pkg"
  done | sort -u
}

clibc_ubuntu_apt_download_pkg_with_docker() {
  local pkg="$1"
  local deb_arch="$2"
  local cache_root="$3"

  command -v docker >/dev/null 2>&1 || return 1
  docker info >/dev/null 2>&1 || return 1

  local image="${CLIBC_UBUNTU_APT_IMAGE:-ubuntu:22.04}"
  local clean_image="${CLIBC_UBUNTU_APT_CLEAN_IMAGE:-1}"
  local had_image=0
  local tmp=""
  local deb_file=""
  local proxy=""

  docker image inspect "$image" >/dev/null 2>&1 && had_image=1 || true
  tmp="$(mktemp -d /tmp/clibc-apt-docker.XXXXXX)"
  proxy="$(clibc_effective_proxy "https://archive.ubuntu.com")"

  local platform=""
  case "$deb_arch" in
    amd64) platform="linux/amd64" ;;
    i386) platform="linux/386" ;;
  esac

  local -a run_cmd=(docker run --rm -v "$tmp:/work" -w /work)
  [[ -n "$platform" ]] && run_cmd+=(--platform "$platform")
  if [[ -n "$proxy" ]]; then
    run_cmd+=(
      -e "http_proxy=$proxy"
      -e "https_proxy=$proxy"
      -e "HTTP_PROXY=$proxy"
      -e "HTTPS_PROXY=$proxy"
      -e "APT_HTTP_PROXY=$proxy"
      -e "APT_HTTPS_PROXY=$proxy"
    )
  fi
  run_cmd+=(
    -e CLIBC_PKG="$pkg"
    -e CLIBC_ARCH="$deb_arch"
    "$image" bash -lc
    'set -euo pipefail
     export DEBIAN_FRONTEND=noninteractive
     if [[ "$CLIBC_ARCH" == "i386" ]]; then
       dpkg --add-architecture i386 >/dev/null 2>&1 || true
     fi
     apt-get update >/dev/null
     apt-get download "${CLIBC_PKG}:${CLIBC_ARCH}" >/dev/null || apt-get download "${CLIBC_PKG}" >/dev/null'
  )

  clibc_log "Apt fallback (docker): package=$pkg arch=$deb_arch image=$image"
  if clibc_is_debug; then
    "${run_cmd[@]}" || {
      rm -rf -- "$tmp"
      if [[ "$had_image" -eq 0 && "$clean_image" == "1" ]]; then
        docker image rm "$image" >/dev/null 2>&1 || true
      fi
      return 1
    }
  else
    "${run_cmd[@]}" >/dev/null 2>&1 || {
      rm -rf -- "$tmp"
      if [[ "$had_image" -eq 0 && "$clean_image" == "1" ]]; then
        docker image rm "$image" >/dev/null 2>&1 || true
      fi
      return 1
    }
  fi

  deb_file="$(find "$tmp" -maxdepth 1 -type f -name "${pkg}_*_${deb_arch}.deb" -print -quit || true)"
  if [[ -z "$deb_file" ]]; then
    deb_file="$(find "$tmp" -maxdepth 1 -type f -name "${pkg}_*.deb" -print -quit || true)"
  fi
  if [[ -z "$deb_file" ]]; then
    rm -rf -- "$tmp"
    if [[ "$had_image" -eq 0 && "$clean_image" == "1" ]]; then
      docker image rm "$image" >/dev/null 2>&1 || true
    fi
    return 1
  fi

  local out_dir="$cache_root/apt_fallback/pkgs"
  mkdir -p -- "$out_dir"
  local out_file="$out_dir/$(basename -- "$deb_file")"
  cp -f -- "$deb_file" "$out_file"
  rm -rf -- "$tmp"

  if [[ "$had_image" -eq 0 && "$clean_image" == "1" ]]; then
    docker image rm "$image" >/dev/null 2>&1 || true
  fi

  printf '%s\n' "$out_file"
}

clibc_copy_soname_from_deb() {
  local deb_file="$1"
  local soname="$2"
  local local_libs="$3"

  local tmp path
  tmp="$(mktemp -d /tmp/clibc-deb-extract.XXXXXX)"
  dpkg-deb -x "$deb_file" "$tmp" >/dev/null 2>&1 || {
    rm -rf -- "$tmp"
    return 1
  }

  path="$(find "$tmp" -type f -name "$soname" -print | head -n 1 || true)"
  if [[ -z "$path" ]]; then
    path="$(find "$tmp" -type l -name "$soname" -print | head -n 1 || true)"
  fi
  if [[ -z "$path" ]]; then
    rm -rf -- "$tmp"
    return 1
  fi

  cp -fL -- "$path" "$local_libs/$soname"
  rm -rf -- "$tmp"
}

# 自动补齐 -W 模式缺失库：
# - 根据 libc 文件识别 glibc 版本 -> Ubuntu suite
# - 读取 Ubuntu 索引，查找 NEEDED 的 soname 对应包并下载提取
clibc_mode_two_resolve_missing() {
  local binary="$1"
  local local_libs="$2"
  local libc_file="$3"
  local deb_arch="$4"

  clibc_require_cmd readelf strings gzip awk dpkg-deb mktemp

  local glibc_series suite cache_base cache_root
  glibc_series="$(clibc_glibc_series_from_libc "$libc_file" || true)"
  [[ -n "$glibc_series" ]] || clibc_die "Cannot detect GLIBC version from libc: $libc_file"
  suite="$(clibc_ubuntu_suite_from_glibc_series "$glibc_series")"

  cache_base="$(clibc_prepare_cache_dir_ubuntu "$(clibc_ubuntu_cache_dir)" "Ubuntu_Download")"
  cache_root="$cache_base/auto_${glibc_series}_${deb_arch}"
  mkdir -p -- "$cache_root/pkgs" "$cache_root/index"
  clibc_log "Auto-resolve missing libs: glibc=$glibc_series suite=$suite arch=$deb_arch"
  clibc_log "Auto-resolve cache: $cache_root"

  local -a needed=()
  local so
  while IFS= read -r so; do
    [[ -n "$so" ]] || continue
    if [[ ! "$so" =~ ^lib[^[:space:]]+\.so([.0-9]+)?$ ]]; then
      clibc_debug "skip invalid candidate: $so"
      continue
    fi
    clibc_is_glibc_baselib "$so" && continue
    needed+=("$so")
  done < <(clibc_collect_candidate_libs "$binary")

  if [[ "${#needed[@]}" -eq 0 ]]; then
    clibc_log "No external NEEDED libraries to resolve."
    return 0
  fi

  clibc_debug "auto-resolve candidates: ${needed[*]}"

  local resolved=0
  local lookup lookup_by_name pocket component pkg filename deb_url deb_path
  local -a pkg_candidates=()
  local pkg_candidate deb_from_apt resolved_this
  for so in "${needed[@]}"; do
    if clibc_local_has_soname "$local_libs" "$so"; then
      clibc_debug "already exists in libs: $so"
      continue
    fi

    clibc_log "Resolving library: $so"
    mapfile -t pkg_candidates < <(clibc_ubuntu_guess_pkg_candidates_from_soname "$so" || true)
    if [[ "${#pkg_candidates[@]}" -gt 0 ]]; then
      clibc_debug "package guess candidates for $so: ${pkg_candidates[*]}"
    fi

    pocket=""
    component=""
    pkg=""
    filename=""

    lookup="$(clibc_ubuntu_find_pkg_for_soname "$suite" "$deb_arch" "$so" "$cache_root" || true)"
    if [[ -n "$lookup" ]]; then
      pocket="$(awk '{print $1}' <<<"$lookup")"
      component="$(awk '{print $2}' <<<"$lookup")"
      pkg="$(awk '{print $3}' <<<"$lookup")"
      clibc_debug "lookup result: pocket=$pocket component=$component package=$pkg"
      filename="$(clibc_ubuntu_find_pkg_filename "$pocket" "$component" "$deb_arch" "$pkg" "$cache_root" || true)"
    else
      clibc_warn "Cannot find Ubuntu package for $so in suite=$suite, fallback to package-name guess."
      for pkg_candidate in "${pkg_candidates[@]}"; do
        lookup_by_name="$(clibc_ubuntu_find_pkg_filename_by_pkg "$suite" "$deb_arch" "$pkg_candidate" "$cache_root" || true)"
        [[ -n "$lookup_by_name" ]] || continue
        pocket="$(awk '{print $1}' <<<"$lookup_by_name")"
        component="$(awk '{print $2}' <<<"$lookup_by_name")"
        filename="$(awk '{print $3}' <<<"$lookup_by_name")"
        pkg="$pkg_candidate"
        clibc_debug "fallback lookup by package: pocket=$pocket component=$component package=$pkg"
        break
      done
    fi

    if [[ -z "$filename" && -n "$pkg" ]]; then
      pkg_candidates=("$pkg" "${pkg_candidates[@]}")
    fi

    if [[ -z "$filename" ]]; then
      resolved_this=0
      for pkg_candidate in "${pkg_candidates[@]}"; do
        deb_from_apt="$(clibc_ubuntu_apt_download_pkg_with_docker "$pkg_candidate" "$deb_arch" "$cache_root" || true)"
        [[ -n "$deb_from_apt" ]] || continue
        if clibc_copy_soname_from_deb "$deb_from_apt" "$so" "$local_libs"; then
          clibc_log "Resolved $so from apt fallback package $pkg_candidate"
          resolved=$((resolved + 1))
          resolved_this=1
          break
        fi
      done
      if [[ "$resolved_this" -eq 1 ]]; then
        continue
      fi
      clibc_warn "Cannot resolve package filename for $so"
      continue
    fi

    deb_url="https://archive.ubuntu.com/ubuntu/${filename}"
    deb_path="$cache_root/pkgs/$(basename -- "$filename")"
    mkdir -p -- "$(dirname -- "$deb_path")"

    if [[ ! -s "$deb_path" ]]; then
      clibc_log "Downloading package: $deb_url"
      clibc_download_file "$deb_url" "$deb_path" || {
        clibc_warn "Failed to download package for $so: $deb_url"
        rm -f -- "$deb_path"
        continue
      }
    else
      clibc_debug "package cache hit: $deb_path"
    fi

    if clibc_copy_soname_from_deb "$deb_path" "$so" "$local_libs"; then
      clibc_log "Resolved $so from package $pkg"
      resolved=$((resolved + 1))
    else
      clibc_warn "Package $pkg downloaded but $so not found inside"
    fi
  done

  clibc_log "Auto-resolve completed: $resolved libraries added."
}
