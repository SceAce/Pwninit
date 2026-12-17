use crate::config::Config;
use crate::elf;
use crate::net::HttpClient;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentifyResult {
    pub method: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buildid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymDbEntry {
    pub id: String,
    pub symbols: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalMatch {
    pub id: String,
    pub match_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HashDbEntry {
    pub id: String,
    pub fingerprint: String,
    pub path: String,
}

pub fn safe_id(id: &str) -> String {
    id.replace(['/', '\\'], "_")
}

pub fn symdb_path(cfg: &Config, id: &str) -> PathBuf {
    cfg.symdb_dir().join(format!("{}.json", safe_id(id)))
}

fn legacy_cache_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache").join("glibc-aio"))
}

pub fn index_libc(cfg: &Config, libc_path: &Path, id: &str) -> Result<()> {
    let dir = cfg.symdb_dir();
    fs::create_dir_all(&dir)?;
    let symbols = elf::symbols_map(libc_path)?;
    let entry = SymDbEntry {
        id: id.to_string(),
        symbols,
    };
    let path = symdb_path(cfg, id);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&entry)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn index_hashdb(cfg: &Config, libc_path: &Path, id: &str) -> Result<()> {
    let Some(fp) = elf::fingerprint(libc_path)? else {
        return Ok(());
    };
    let dir = cfg.hashdb_dir();
    fs::create_dir_all(&dir)?;
    let entry = HashDbEntry {
        id: id.to_string(),
        fingerprint: fp.clone(),
        path: libc_path.display().to_string(),
    };
    let path = dir.join(format!("{}.json", &fp[..16.min(fp.len())]));
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&entry)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn lookup_hashdb_dir(dir: &Path, fp: &str) -> Option<String> {
    let path = dir.join(format!("{}.json", &fp[..16.min(fp.len())]));
    let text = fs::read_to_string(path).ok()?;
    let entry: HashDbEntry = serde_json::from_str(&text).ok()?;
    Some(entry.id)
}

pub fn identify(cfg: &Config, libc_path: &Path, offline: bool) -> Result<Option<IdentifyResult>> {
    elf::ensure_elf(libc_path)?;
    let buildid = elf::build_id(libc_path)?;
    let offline = offline || cfg.offline;

    if let Some(bid) = &buildid {
        if !offline {
            if let Ok(Some(id)) = lookup_buildid(cfg, bid) {
                return Ok(Some(IdentifyResult {
                    method: "buildid".to_string(),
                    id,
                    buildid: Some(bid.clone()),
                }));
            }
        }
    }

    if let Some(fp) = elf::fingerprint(libc_path)? {
        if let Some(id) = lookup_hashdb_dir(&cfg.hashdb_dir(), &fp) {
            return Ok(Some(IdentifyResult {
                method: "fingerprint".to_string(),
                id,
                buildid,
            }));
        }
        if let Some(legacy) = legacy_cache_dir() {
            if let Some(id) = lookup_hashdb_dir(&legacy.join("hashdb"), &fp) {
                return Ok(Some(IdentifyResult {
                    method: "fingerprint".to_string(),
                    id,
                    buildid,
                }));
            }
        }
        // 兜底：扫描本地已安装的 glibc 目录
        if let Some(root) = cfg.glibc_root.as_deref() {
            let libs = root.join("libs");
            if libs.is_dir() {
                if let Ok(entries) = fs::read_dir(&libs) {
                    for entry in entries.flatten() {
                        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                            continue;
                        }
                        let Some(id) = entry.file_name().to_str().map(|s| s.to_string()) else {
                            continue;
                        };
                        if id == "build" {
                            continue;
                        }
                        if let Some(libc) = crate::glibc_aio::deb::find_libc(&entry.path()) {
                            if let Ok(Some(other)) = elf::fingerprint(&libc) {
                                if other == fp {
                                    return Ok(Some(IdentifyResult {
                                        method: "fingerprint-scan".to_string(),
                                        id,
                                        buildid,
                                    }));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(None)
}

fn extract_id_from_libc_rip(value: &serde_json::Value) -> Option<String> {
    if let Some(arr) = value.as_array() {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                return Some(id.strip_prefix("libc6_").unwrap_or(id).to_string());
            }
        }
        return None;
    }
    if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
        return Some(id.strip_prefix("libc6_").unwrap_or(id).to_string());
    }
    if let Some(arr) = value.get("libs").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                return Some(id.strip_prefix("libc6_").unwrap_or(id).to_string());
            }
        }
    }
    None
}

pub fn lookup_buildid(cfg: &Config, buildid: &str) -> Result<Option<String>> {
    let client = crate::glibc_aio::http(cfg)?;
    let body = serde_json::json!({ "buildid": buildid });
    let value = match client.post_json("https://libc.rip/api/find", &body) {
        Ok(v) => v,
        Err(e) => {
            crate::output::Ui::new(false, false, false, 0, true)
                .debug(&format!("libc.rip buildid 查询失败: {}", e));
            return Ok(None);
        }
    };
    Ok(extract_id_from_libc_rip(&value))
}

pub fn libc_rip_find_symbols(cfg: &Config, symbols: &BTreeMap<String, u64>) -> Result<Vec<String>> {
    let client: HttpClient = crate::glibc_aio::http(cfg)?;
    let mut obj = serde_json::Map::new();
    for (name, addr) in symbols {
        obj.insert(
            name.clone(),
            serde_json::Value::String(format!("{:#x}", addr)),
        );
    }
    let body = serde_json::json!({ "symbols": obj });
    let value = client
        .post_json("https://libc.rip/api/find", &body)
        .context("libc.rip 符号查询失败")?;
    let mut ids = Vec::new();
    if let Some(arr) = value.as_array() {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                ids.push(id.to_string());
            }
        }
    } else if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
        ids.push(id.to_string());
    }
    Ok(ids)
}

pub fn search_local_symbols(
    cfg: &Config,
    symbols: &BTreeMap<String, u64>,
    tol: u64,
) -> Result<Vec<LocalMatch>> {
    if symbols.is_empty() {
        return Ok(Vec::new());
    }
    let mut dirs = vec![cfg.symdb_dir()];
    if let Some(legacy) = legacy_cache_dir() {
        dirs.push(legacy.join("symdb"));
    }
    let mut results = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(entry): Result<SymDbEntry, _> = serde_json::from_str(&text) else {
                continue;
            };
            let mut matched = 0usize;
            for (name, target) in symbols {
                if let Some(local) = entry.symbols.get(name) {
                    let diff = local.abs_diff(*target);
                    if diff <= tol {
                        matched += 1;
                    }
                }
            }
            if matched == symbols.len() {
                results.push(LocalMatch {
                    id: entry.id,
                    match_count: matched,
                });
            }
        }
    }
    results.sort_by(|a, b| b.match_count.cmp(&a.match_count).then(a.id.cmp(&b.id)));
    results.dedup_by(|a, b| a.id == b.id);
    Ok(results)
}

pub fn load_symbols_from_target(
    cfg: &Config,
    target: &str,
    select: Option<usize>,
) -> Result<(String, Vec<elf::SymbolInfo>)> {
    let path = Path::new(target);
    if path.is_file() {
        elf::ensure_elf(path)?;
        let syms = elf::symbols(path)?;
        return Ok((target.to_string(), syms));
    }
    let dir = crate::glibc_aio::find_installed(cfg, target, select)?;
    let libc = crate::glibc_aio::deb::find_libc(&dir)
        .ok_or_else(|| anyhow::anyhow!("目录中找不到 libc: {}", dir.display()))?;
    let id = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(target)
        .to_string();
    let syms = elf::symbols(&libc)?;
    Ok((id, syms))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffReport {
    pub a: String,
    pub b: String,
    pub added: Vec<elf::SymbolInfo>,
    pub removed: Vec<elf::SymbolInfo>,
    pub changed: Vec<ChangedSymbol>,
    pub security_diff: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangedSymbol {
    pub name: String,
    pub old: u64,
    pub new: u64,
}

pub fn diff(a_path: &Path, b_path: &Path) -> Result<DiffReport> {
    elf::ensure_elf(a_path)?;
    elf::ensure_elf(b_path)?;
    let a_map: BTreeMap<String, elf::SymbolInfo> = elf::symbols(a_path)?
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();
    let b_map: BTreeMap<String, elf::SymbolInfo> = elf::symbols(b_path)?
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (name, sym) in &b_map {
        match a_map.get(name) {
            None => added.push(sym.clone()),
            Some(old) if old.addr != sym.addr => changed.push(ChangedSymbol {
                name: name.clone(),
                old: old.addr,
                new: sym.addr,
            }),
            _ => {}
        }
    }
    for (name, sym) in &a_map {
        if !b_map.contains_key(name) {
            removed.push(sym.clone());
        }
    }
    let mut security_diff = Vec::new();
    let a_sec = elf::checksec(a_path)?;
    let b_sec = elf::checksec(b_path)?;
    if a_sec.relro != b_sec.relro {
        security_diff.push(format!("relro: {} -> {}", a_sec.relro, b_sec.relro));
    }
    if a_sec.canary != b_sec.canary {
        security_diff.push(format!("canary: {} -> {}", a_sec.canary, b_sec.canary));
    }
    if a_sec.nx != b_sec.nx {
        security_diff.push(format!("nx: {} -> {}", a_sec.nx, b_sec.nx));
    }
    if a_sec.pie != b_sec.pie {
        security_diff.push(format!("pie: {} -> {}", a_sec.pie, b_sec.pie));
    }
    if a_sec.runpath != b_sec.runpath {
        security_diff.push(format!(
            "runpath: {:?} -> {:?}",
            a_sec.runpath, b_sec.runpath
        ));
    }
    Ok(DiffReport {
        a: a_path.display().to_string(),
        b: b_path.display().to_string(),
        added,
        removed,
        changed,
        security_diff,
    })
}
