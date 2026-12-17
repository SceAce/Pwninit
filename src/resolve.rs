use crate::config::Config;
use crate::elf;
use crate::glibc_aio::deb;
use crate::output::Ui;
use anyhow::{anyhow, Context, Result};
use flate2::read::GzDecoder;
use regex::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn is_glibc_baselib(name: &str) -> bool {
    name == "libc.so.6"
        || name.starts_with("ld-linux")
        || matches!(
            name,
            "libpthread.so.0"
                | "libdl.so.2"
                | "librt.so.1"
                | "libm.so.6"
                | "libresolv.so.2"
                | "libutil.so.1"
                | "libnsl.so.1"
        )
        || (name.starts_with("libnss_") && name.contains(".so"))
}

fn valid_soname(name: &str) -> bool {
    let re = Regex::new(r"^lib[^\s]+\.so(\.[0-9]+)?$").unwrap();
    re.is_match(name)
}

pub fn glibc_series_from_libc(libc: &Path) -> Option<String> {
    let bytes = fs::read(libc).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let re = Regex::new(r"GLIBC_([0-9]+\.[0-9]+)").unwrap();
    let mut best: Option<(u32, u32, String)> = None;
    for cap in re.captures_iter(&text) {
        let raw = &cap[1];
        let mut parts = raw.split('.');
        let maj: u32 = parts.next()?.parse().ok()?;
        let min: u32 = parts.next()?.parse().ok()?;
        let better = match &best {
            None => true,
            Some((bmaj, bmin, _)) => (maj, min) > (*bmaj, *bmin),
        };
        if better {
            best = Some((maj, min, raw.to_string()));
        }
    }
    best.map(|(_, _, s)| s)
}

pub fn suite_from_series(series: &str) -> &'static str {
    match series {
        "2.31" => "focal",
        "2.35" => "jammy",
        "2.37" => "lunar",
        "2.38" => "mantic",
        "2.39" => "noble",
        "2.40" => "oracular",
        "2.41" => "plucky",
        _ => "noble",
    }
}

fn local_has_soname(local_libs: &Path, soname: &str) -> bool {
    walkdir::WalkDir::new(local_libs)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_str().map(|n| n == soname).unwrap_or(false) && e.path().exists())
}

fn collect_required(local_libs: &Path, binary: &Path) -> Result<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    let mut add_needed = |path: &Path| {
        if let Ok(needed) = elf::needed_libs(path) {
            for n in needed {
                if valid_soname(&n) && !is_glibc_baselib(&n) {
                    set.insert(n);
                }
            }
        }
    };
    add_needed(binary);
    for entry in walkdir::WalkDir::new(local_libs)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file()
            && entry
                .file_name()
                .to_str()
                .map(|n| n.contains(".so"))
                .unwrap_or(false)
            && elf::is_elf(entry.path())
        {
            add_needed(entry.path());
        }
    }
    Ok(set)
}

fn find_aio_lib_dir(cfg: &Config, series: &str, arch: &str) -> Option<PathBuf> {
    let libs_root = cfg.glibc_root.as_ref()?.join("libs");
    if !libs_root.is_dir() {
        return None;
    }
    let suffix = format!("_{}", arch);
    let mut dirs: Vec<PathBuf> = fs::read_dir(&libs_root)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains(series) && n.ends_with(&suffix))
                    .unwrap_or(false)
        })
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

fn copy_file_to_local(src: &Path, local_libs: &Path, soname: &str) -> Result<()> {
    let real = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    let dest = local_libs.join(soname);
    if dest.exists() || fs::symlink_metadata(&dest).is_ok() {
        let _ = fs::remove_file(&dest);
    }
    fs::copy(&real, &dest)
        .with_context(|| format!("复制依赖库失败: {} -> {}", real.display(), dest.display()))?;
    let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
    Ok(())
}

fn find_file_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    walkdir::WalkDir::new(dir)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_str().map(|n| n == name).unwrap_or(false) && e.path().exists())
        .map(|e| e.into_path())
}

fn fetch_cached(client: &crate::net::HttpClient, url: &str, cache: &Path) -> Result<Vec<u8>> {
    if cache.is_file() {
        return Ok(fs::read(cache)?);
    }
    let bytes = client.get_bytes(url)?;
    if let Some(parent) = cache.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::write(cache, &bytes);
    Ok(bytes)
}

fn gunzip_text(bytes: &[u8]) -> Result<String> {
    let mut out = Vec::new();
    GzDecoder::new(bytes)
        .read_to_end(&mut out)
        .context("gzip 解压失败")?;
    Ok(String::from_utf8_lossy(&out).to_string())
}

fn find_pkg_for_soname(
    client: &crate::net::HttpClient,
    cfg: &Config,
    suite: &str,
    arch: &str,
    soname: &str,
) -> Result<Option<(String, String, String)>> {
    let pockets = [suite.to_string(), format!("{}-updates", suite)];
    let components = ["main", "universe", "multiverse", "restricted"];
    let index_cache = cfg.index_dir().join("ubuntu");
    for pocket in &pockets {
        for component in components {
            let url = format!(
                "https://archive.ubuntu.com/ubuntu/dists/{}/{}/Contents-{}.gz",
                pocket, component, arch
            );
            let cache = index_cache.join(format!("contents_{}_{}_{}.gz", pocket, component, arch));
            let Ok(bytes) = fetch_cached(client, &url, &cache) else {
                continue;
            };
            let Ok(text) = gunzip_text(&bytes) else {
                let _ = fs::remove_file(&cache);
                continue;
            };
            for line in text.lines() {
                let mut fields = line.split_whitespace();
                let Some(path) = fields.next() else { continue };
                let Some(pkg_field) = fields.next() else {
                    continue;
                };
                let basename = Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                if basename != soname {
                    continue;
                }
                let pkg_field = pkg_field.split(',').next().unwrap_or(pkg_field);
                let pkg = pkg_field
                    .rsplit('/')
                    .next()
                    .unwrap_or(pkg_field)
                    .to_string();
                if !pkg.is_empty() {
                    return Ok(Some((pocket.clone(), component.to_string(), pkg)));
                }
            }
        }
    }
    Ok(None)
}

fn find_pkg_filename(
    client: &crate::net::HttpClient,
    cfg: &Config,
    pocket: &str,
    component: &str,
    arch: &str,
    pkg: &str,
) -> Result<Option<String>> {
    let url = format!(
        "https://archive.ubuntu.com/ubuntu/dists/{}/{}/binary-{}/Packages.gz",
        pocket, component, arch
    );
    let cache = cfg
        .index_dir()
        .join("ubuntu")
        .join(format!("packages_{}_{}_{}.gz", pocket, component, arch));
    let bytes = fetch_cached(client, &url, &cache)?;
    let text = gunzip_text(&bytes)?;
    for stanza in text.split("\n\n") {
        let mut p = "";
        let mut a = "";
        let mut f = "";
        for line in stanza.lines() {
            if let Some(v) = line.strip_prefix("Package: ") {
                p = v.trim();
            } else if let Some(v) = line.strip_prefix("Architecture: ") {
                a = v.trim();
            } else if let Some(v) = line.strip_prefix("Filename: ") {
                f = v.trim();
            }
        }
        if p == pkg && (a == arch || a == "all") && !f.is_empty() {
            return Ok(Some(f.to_string()));
        }
    }
    Ok(None)
}

fn copy_soname_from_deb(deb_file: &Path, soname: &str, local_libs: &Path) -> Result<bool> {
    let tmp = TempDir::new()?;
    if deb::extract_deb(deb_file, tmp.path()).is_err() {
        return Ok(false);
    }
    if let Some(found) = find_file_in_dir(tmp.path(), soname) {
        let real = fs::canonicalize(&found).unwrap_or(found);
        copy_file_to_local(&real, local_libs, soname)?;
        return Ok(true);
    }
    Ok(false)
}

/// 自动补齐缺失的 NEEDED 依赖库。
pub fn resolve_missing(
    cfg: &Config,
    ui: &Ui,
    binary: &Path,
    local_libs: &Path,
    libc_path: &Path,
    arch: &str,
) -> Result<usize> {
    let required = collect_required(local_libs, binary)?;
    let missing: Vec<String> = required
        .into_iter()
        .filter(|so| !local_has_soname(local_libs, so))
        .collect();
    if missing.is_empty() {
        ui.info("没有需要自动补齐的外部依赖库。");
        return Ok(0);
    }
    let Some(series) = glibc_series_from_libc(libc_path) else {
        ui.warn("无法从 libc 检测 GLIBC 版本，跳过自动补齐。");
        return Ok(0);
    };
    let suite = suite_from_series(&series);
    ui.info(&format!(
        "自动补齐缺失库: glibc={} suite={} arch={}",
        series, suite, arch
    ));
    let aio_dir = find_aio_lib_dir(cfg, &series, arch);
    let client = crate::glibc_aio::http(cfg).ok();
    let mut resolved = 0usize;

    for so in missing {
        ui.info(&format!("解析依赖库: {}", so));
        if let Some(dir) = &aio_dir {
            if let Some(found) = find_file_in_dir(dir, &so) {
                copy_file_to_local(&found, local_libs, &so)?;
                ui.ok(&format!("从 glibc-all-in-one 补齐: {}", so));
                resolved += 1;
                continue;
            }
        }
        if cfg.offline {
            ui.warn(&format!("离线模式下无法补齐: {}", so));
            continue;
        }
        let Some(client) = client.as_ref() else {
            ui.warn("HTTP 客户端初始化失败，跳过补齐");
            continue;
        };
        let lookup = match find_pkg_for_soname(client, cfg, suite, arch, &so) {
            Ok(v) => v,
            Err(e) => {
                ui.warn(&format!("查询 Ubuntu 索引失败: {}", e));
                None
            }
        };
        let Some((pocket, component, pkg)) = lookup else {
            ui.warn(&format!("在 Ubuntu suite={} 中找不到 {} 对应包", suite, so));
            continue;
        };
        let filename = match find_pkg_filename(client, cfg, &pocket, &component, arch, &pkg) {
            Ok(Some(f)) => f,
            Ok(None) => {
                ui.warn(&format!("找不到包 {} 的文件名", pkg));
                continue;
            }
            Err(e) => {
                ui.warn(&format!("读取 Packages 索引失败: {}", e));
                continue;
            }
        };
        let url = format!("https://archive.ubuntu.com/ubuntu/{}", filename);
        let deb_name = Path::new(&filename)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("package.deb");
        let deb_path = cfg.cache_dir.join("debs").join(deb_name);
        if !deb_path.is_file() {
            ui.info(&format!("下载依赖包: {}", pkg));
            if let Err(e) = client.download_to(&url, &deb_path) {
                ui.warn(&format!("下载失败: {}", e));
                continue;
            }
        }
        match copy_soname_from_deb(&deb_path, &so, local_libs) {
            Ok(true) => {
                ui.ok(&format!("已从包 {} 补齐 {}", pkg, so));
                resolved += 1;
            }
            Ok(false) => ui.warn(&format!("包 {} 内未找到 {}", pkg, so)),
            Err(e) => ui.warn(&format!("解包 {} 失败: {}", pkg, e)),
        }
    }
    ui.info(&format!("自动补齐完成：新增 {} 个库", resolved));
    Ok(resolved)
}

pub fn ensure_patchelf() -> Result<()> {
    let status = std::process::Command::new("patchelf")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(anyhow!(
            "缺少依赖命令 patchelf，请先安装（例如 apt install patchelf）"
        )),
    }
}
