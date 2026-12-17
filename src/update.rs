use crate::config::Config;
use crate::net::require_network;
use crate::output::Ui;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn target_asset_name() -> Result<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => bail!("当前架构没有预编译发布包: {}", other),
    };
    Ok(format!("pwninit-linux-{}", arch))
}

fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse().ok())
            .collect()
    };
    parse(a).cmp(&parse(b))
}

fn latest_release(cfg: &Config) -> Result<Value> {
    require_network(cfg.offline, "检查更新")?;
    let client = crate::glibc_aio::http(cfg)?;
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        cfg.update_repo
    );
    match client.get_json(&url) {
        Ok(v) => Ok(v),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("404") {
                bail!("仓库 {} 尚未发布 Release 或仓库不存在", cfg.update_repo);
            }
            Err(e).context("获取 GitHub Release 失败")
        }
    }
}

pub fn update(cfg: &Config, ui: &Ui, check_only: bool) -> Result<()> {
    let release = latest_release(cfg)?;
    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Release 缺少 tag_name"))?;
    let current = env!("CARGO_PKG_VERSION");
    let newer = compare_versions(tag, current) == std::cmp::Ordering::Greater;

    if ui.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "current": current,
                "latest": tag,
                "update_available": newer,
            }))?
        );
        if check_only {
            return Ok(());
        }
    } else if newer {
        ui.info(&format!("发现新版本: {}（当前 {}）", tag, current));
    } else {
        ui.ok(&format!("已是最新版本: {}", current));
        if check_only {
            return Ok(());
        }
    }

    if check_only {
        return Ok(());
    }
    if !newer {
        return Ok(());
    }

    let asset_name = target_asset_name()?;
    let assets = release
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("Release 缺少 assets"))?;
    let asset_url = assets
        .iter()
        .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(asset_name.as_str()))
        .and_then(|a| a.get("browser_download_url").and_then(|v| v.as_str()))
        .ok_or_else(|| anyhow!("Release 中找不到资源: {}", asset_name))?;
    let sha_url = assets
        .iter()
        .find(|a| {
            a.get("name").and_then(|v| v.as_str())
                == Some(format!("{}.sha256", asset_name).as_str())
        })
        .and_then(|a| a.get("browser_download_url").and_then(|v| v.as_str()));

    let client = crate::glibc_aio::http(cfg)?;
    ui.info(&format!("下载更新: {}", asset_url));
    let bytes = client.get_bytes(asset_url)?;
    if let Some(sha_url) = sha_url {
        let sha_text = client.get_text(sha_url)?;
        let expected = sha_text.split_whitespace().next().unwrap_or("");
        let actual = hex(&Sha256::digest(&bytes));
        if !expected.is_empty() && !actual.eq_ignore_ascii_case(expected) {
            bail!(
                "更新包 SHA256 校验失败（expected={}, actual={}）",
                expected,
                actual
            );
        }
        ui.debug("SHA256 校验通过");
    } else {
        ui.warn("Release 未提供 .sha256 文件，跳过校验");
    }

    let current_exe = std::env::current_exe()?;
    let parent = current_exe
        .parent()
        .ok_or_else(|| anyhow!("无法取得当前可执行文件目录"))?
        .to_path_buf();
    let tmp_path: PathBuf = parent.join(format!(".pwninit-update-{}", std::process::id()));
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.flush()?;
    }
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))?;
    if let Err(e) = fs::rename(&tmp_path, &current_exe) {
        let _ = fs::remove_file(&tmp_path);
        return Err(anyhow!("替换可执行文件失败: {}", e));
    }
    ui.ok(&format!("已更新到 {}: {}", tag, current_exe.display()));
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}
