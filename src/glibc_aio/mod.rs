pub mod build;
pub mod deb;

use crate::config::Config;
use crate::net::{require_network, HttpClient};
use crate::output::Ui;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub struct Mirror {
    pub name: &'static str,
    pub url: &'static str,
    pub fallback: bool,
}

pub const MIRRORS: &[Mirror] = &[
    Mirror {
        name: "tuna",
        url: "https://mirror.tuna.tsinghua.edu.cn/ubuntu/pool/main/g/glibc",
        fallback: false,
    },
    Mirror {
        name: "ustc",
        url: "https://mirrors.ustc.edu.cn/ubuntu/pool/main/g/glibc",
        fallback: false,
    },
    Mirror {
        name: "ubuntu-archive",
        url: "https://archive.ubuntu.com/ubuntu/pool/main/g/glibc",
        fallback: false,
    },
    Mirror {
        name: "old-releases",
        url: "https://old-releases.ubuntu.com/ubuntu/pool/main/g/glibc",
        fallback: true,
    },
];

pub fn http(cfg: &Config) -> Result<HttpClient> {
    HttpClient::new(cfg.proxy.as_deref(), 30)
}

pub fn parse_package_ids(html: &str) -> Vec<String> {
    let re = Regex::new(r"libc6_(2\.[0-9]+-[0-9]ubuntu[0-9.]*_(?:amd64|i386|arm64))\.deb")
        .expect("valid regex");
    let mut set = BTreeSet::new();
    for cap in re.captures_iter(html) {
        if let Some(m) = cap.get(1) {
            set.insert(m.as_str().to_string());
        }
    }
    set.into_iter().collect()
}

pub fn mirror_list(ui: &Ui, json: bool) -> Result<()> {
    let items: Vec<serde_json::Value> = MIRRORS
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "url": m.url,
                "type": if m.fallback { "fallback" } else { "regular" }
            })
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&items)?);
    } else {
        for m in MIRRORS {
            let ty = if m.fallback { "fallback" } else { "regular" };
            ui.plain(&format!("  {:<18} {:<64} [{}]", m.name, m.url, ty));
        }
    }
    Ok(())
}

pub fn mirror_update(cfg: &Config, ui: &Ui) -> Result<()> {
    require_network(cfg.offline, "更新镜像列表")?;
    let root = cfg.require_glibc_root()?.to_path_buf();
    let client = http(cfg)?;
    let mut regular = BTreeSet::new();
    let mut fallback = BTreeSet::new();

    for mirror in MIRRORS {
        ui.info(&format!("拉取镜像列表: {} ({})", mirror.name, mirror.url));
        match client.get_text(mirror.url) {
            Ok(html) => {
                let ids = parse_package_ids(&html);
                ui.debug(&format!("{} 解析到 {} 个包", mirror.name, ids.len()));
                if mirror.fallback {
                    fallback.extend(ids);
                } else {
                    regular.extend(ids);
                }
            }
            Err(e) => ui.warn(&format!("镜像 {} 拉取失败: {}", mirror.name, e)),
        }
    }

    if regular.is_empty() && fallback.is_empty() {
        bail!("所有镜像均拉取失败，未更新 list 文件");
    }
    let fallback_only: Vec<String> = fallback.difference(&regular).cloned().collect();
    let mut text = String::new();
    for id in &regular {
        text.push_str(id);
        text.push('\n');
    }
    text.push_str("[old]\n");
    for id in &fallback_only {
        text.push_str(id);
        text.push('\n');
    }
    let list_path = root.join("list");
    let tmp = list_path.with_extension("tmp");
    fs::write(&tmp, text).with_context(|| format!("写入列表失败: {}", tmp.display()))?;
    fs::rename(&tmp, &list_path)
        .with_context(|| format!("更新列表失败: {}", list_path.display()))?;
    ui.ok(&format!(
        "已保存 {} 个常规包 + {} 个旧版本包到 {}",
        regular.len(),
        fallback_only.len(),
        list_path.display()
    ));
    Ok(())
}

pub fn load_list(cfg: &Config) -> Result<Vec<String>> {
    let path = cfg.list_file()?;
    if !path.is_file() {
        bail!(
            "找不到 glibc 包列表: {}。请先运行 `pwninit libc mirror update`。",
            path.display()
        );
    }
    read_list_file(&path)
}

pub fn read_list_file(path: &Path) -> Result<Vec<String>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("读取列表失败: {}", path.display()))?;
    Ok(text
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && *line != "[old]")
        .map(|line| line.to_string())
        .collect())
}

pub fn search_versions(cfg: &Config, query: &str) -> Result<Vec<String>> {
    let ids = load_list(cfg)?;
    Ok(crate::interact::fuzzy_matches(&ids, query))
}

pub fn resolve_id(cfg: &Config, query: &str, select: Option<usize>) -> Result<String> {
    let query = query.strip_prefix("libc6_").unwrap_or(query);
    if query.contains('/') || query.contains("..") {
        bail!("非法版本标识: {}", query);
    }
    let ids = load_list(cfg)?;
    if ids.iter().any(|id| id == query) {
        return Ok(query.to_string());
    }
    let matches = crate::interact::fuzzy_matches(&ids, query);
    if matches.is_empty() {
        bail!("未找到匹配的 glibc 包: {}", query);
    }
    if let Some(n) = select {
        if n == 0 || n > matches.len() {
            bail!("--select 超出范围: {}（共 {} 个候选）", n, matches.len());
        }
        return Ok(matches[n - 1].clone());
    }
    if matches.len() == 1 {
        return Ok(matches[0].clone());
    }
    if crate::interact::can_prompt() {
        let idx =
            crate::interact::fuzzy_select("匹配到多个 glibc 包（可输入关键字过滤）", &matches)?;
        return Ok(matches[idx].clone());
    }
    let preview: Vec<String> = matches.iter().take(20).cloned().collect();
    bail!(
        "匹配到多个 glibc 包（{} 个），请提供更具体的版本或使用 --select N:\n  {}",
        matches.len(),
        preview.join("\n  ")
    );
}

fn mirror_order(requested: Option<&str>) -> Result<Vec<Mirror>> {
    if let Some(name) = requested.filter(|s| !s.is_empty()) {
        let mut out = Vec::new();
        for m in MIRRORS {
            if m.name == name {
                out.push(*m);
            }
        }
        if out.is_empty() {
            bail!("未知镜像: {}（使用 `pwninit libc mirror list` 查看）", name);
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    out.extend(MIRRORS.iter().filter(|m| !m.fallback).copied());
    out.extend(MIRRORS.iter().filter(|m| m.fallback).copied());
    Ok(out)
}

pub struct InstallOptions<'a> {
    pub mirror: Option<&'a str>,
    pub no_dbg: bool,
    pub keep_deb: bool,
    pub select: Option<usize>,
}

pub fn install(
    cfg: &Config,
    ui: &Ui,
    id_or_query: &str,
    opts: &InstallOptions<'_>,
) -> Result<PathBuf> {
    require_network(cfg.offline, "下载 glibc 包")?;
    let id = resolve_id(cfg, id_or_query, opts.select)?;
    let libs_root = cfg.libs_dir()?;
    let debs_root = cfg.debs_dir()?;
    fs::create_dir_all(&libs_root)?;
    fs::create_dir_all(&debs_root)?;

    let out_dir = libs_root.join(&id);
    if out_dir.is_dir() {
        ui.info(&format!("已下载，跳过: {}", out_dir.display()));
        index_installed_dir(cfg, ui, &id, &out_dir)?;
        return Ok(out_dir);
    }

    let client = http(cfg)?;
    let mirrors = mirror_order(opts.mirror.or(cfg.mirror.as_deref()))?;
    let mut prefixes = vec!["libc6"];
    if !opts.no_dbg {
        prefixes.push("libc6-dbg");
    }

    let result = (|| -> Result<()> {
        for prefix in &prefixes {
            let deb_name = format!("{}_{}.deb", prefix, id);
            let deb_path = debs_root.join(&deb_name);
            let mut downloaded = false;
            let mut last_err = None;
            for m in &mirrors {
                let url = format!("{}/{}_{}.deb", m.url, prefix, id);
                ui.info(&format!("下载 {} <- {}", deb_name, m.name));
                match client.get_bytes(&url) {
                    Ok(bytes) if !bytes.is_empty() => {
                        fs::write(&deb_path, &bytes)
                            .with_context(|| format!("写入失败: {}", deb_path.display()))?;
                        downloaded = true;
                        break;
                    }
                    Ok(_) => last_err = Some(anyhow!("空响应: {}", url)),
                    Err(e) => last_err = Some(e),
                }
            }
            if !downloaded {
                return Err(last_err.unwrap_or_else(|| anyhow!("无法下载 {}", deb_name)));
            }
            if *prefix == "libc6" {
                fs::create_dir_all(&out_dir)?;
                deb::extract_deb(&deb_path, &out_dir)?;
            } else {
                let dbg_dir = out_dir.join(".debug");
                deb::extract_deb(&deb_path, &dbg_dir)?;
            }
        }
        Ok(())
    })();

    if let Err(e) = result {
        if out_dir.exists() {
            let _ = fs::remove_dir_all(&out_dir);
        }
        return Err(e);
    }

    if !opts.keep_deb {
        for prefix in &prefixes {
            let deb_path = debs_root.join(format!("{}_{}.deb", prefix, id));
            let _ = fs::remove_file(deb_path);
        }
    }

    index_installed_dir(cfg, ui, &id, &out_dir)?;
    ui.ok(&format!("已下载到 {}", out_dir.display()));
    Ok(out_dir)
}

pub fn index_installed_dir(cfg: &Config, ui: &Ui, id: &str, dir: &Path) -> Result<()> {
    if let Some(libc) = deb::find_libc(dir) {
        if let Err(e) = crate::libc::index_libc(cfg, &libc, id) {
            ui.warn(&format!("建立符号索引失败: {}", e));
        }
        if let Err(e) = crate::libc::index_hashdb(cfg, &libc, id) {
            ui.warn(&format!("建立指纹索引失败: {}", e));
        }
    }
    Ok(())
}

pub fn installed(cfg: &Config) -> Result<Vec<String>> {
    let libs_root = cfg.libs_dir()?;
    if !libs_root.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(&libs_root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if name != "build" {
                    out.push(name.to_string());
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

pub fn find_installed(cfg: &Config, id_or_query: &str, select: Option<usize>) -> Result<PathBuf> {
    let libs_root = cfg.libs_dir()?;
    let installed = installed(cfg)?;
    if installed.iter().any(|id| id == id_or_query) {
        return Ok(libs_root.join(id_or_query));
    }
    let matches = crate::interact::fuzzy_matches(&installed, id_or_query);
    if matches.is_empty() {
        bail!("本地未安装匹配的 glibc: {}", id_or_query);
    }
    if let Some(n) = select {
        if n == 0 || n > matches.len() {
            bail!("--select 超出范围");
        }
        return Ok(libs_root.join(&matches[n - 1]));
    }
    if matches.len() == 1 {
        return Ok(libs_root.join(&matches[0]));
    }
    if crate::interact::can_prompt() {
        let idx = crate::interact::fuzzy_select("本地匹配到多个 glibc，请选择", &matches)?;
        return Ok(libs_root.join(&matches[idx]));
    }
    bail!("本地匹配到多个 glibc: {}", matches.join(", "));
}

pub fn remove(cfg: &Config, id_or_query: &str, select: Option<usize>) -> Result<()> {
    let dir = find_installed(cfg, id_or_query, select)?;
    let Some(id) = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
    else {
        bail!("无法确定要删除的目录");
    };
    if crate::interact::can_prompt()
        && !crate::interact::confirm(&format!("确认删除本地 glibc {}?", id), false)?
    {
        bail!("已取消删除");
    }
    fs::remove_dir_all(&dir).with_context(|| format!("删除失败: {}", dir.display()))?;
    let _ = fs::remove_file(crate::libc::symdb_path(cfg, &id));
    Ok(())
}

/// 兼容已有 glibc-all-in-one 目录：扫描 libs/<id> 建立本地索引。
pub fn index_existing_root(cfg: &Config, ui: &Ui, root: &Path) -> Result<usize> {
    let libs = root.join("libs");
    if !libs.is_dir() {
        bail!("目录中没有 libs/: {}", libs.display());
    }
    let mut count = 0usize;
    for entry in fs::read_dir(&libs)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        if id == "build" {
            continue;
        }
        if let Some(libc) = deb::find_libc(&entry.path()) {
            crate::libc::index_libc(cfg, &libc, &id)?;
            crate::libc::index_hashdb(cfg, &libc, &id)?;
            count += 1;
            ui.debug(&format!("已索引 {}", id));
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_package_ids() {
        let html = r#"
        <a href="libc6_2.39-0ubuntu8.13_amd64.deb">x</a>
        <a href="libc6_2.35-0ubuntu3.8_i386.deb">x</a>
        <a href="libc6-dbg_2.39-0ubuntu8.13_amd64.deb">x</a>
        "#;
        let ids = parse_package_ids(html);
        assert_eq!(
            ids,
            vec![
                "2.35-0ubuntu3.8_i386".to_string(),
                "2.39-0ubuntu8.13_amd64".to_string()
            ]
        );
    }
}
