use crate::output::Ui;
use anyhow::{bail, Context, Result};
use chrono::Local;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn canonical_binary(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn backup_dir(binary: &Path) -> Result<PathBuf> {
    let real = canonical_binary(binary);
    let parent = real
        .parent()
        .ok_or_else(|| anyhow::anyhow!("无法取得二进制所在目录: {}", binary.display()))?;
    Ok(parent.join(".pwninit-backups"))
}

pub fn backup_base(binary: &Path) -> String {
    canonical_binary(binary)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("binary")
        .to_string()
}

pub fn create_backup(ui: &Ui, binary: &Path, mode: &str) -> Result<PathBuf> {
    let dir = backup_dir(binary)?;
    fs::create_dir_all(&dir).with_context(|| format!("创建备份目录失败: {}", dir.display()))?;
    let base = backup_base(binary);
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let pid = std::process::id();
    let bak = dir.join(format!("{}.{}-{}.bak", base, stamp, pid));
    let meta = dir.join(format!("{}.{}-{}.meta", base, stamp, pid));
    fs::copy(binary, &bak)
        .with_context(|| format!("备份失败: {} -> {}", binary.display(), bak.display()))?;
    let content = format!(
        "time={}\nbinary={}\nbackup={}\nmode={}\n",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        canonical_binary(binary).display(),
        bak.display(),
        mode
    );
    let _ = fs::write(&meta, content);
    ui.info(&format!("已创建备份: {}", bak.display()));
    Ok(bak)
}

pub fn list_backups(binary: &Path) -> Result<Vec<PathBuf>> {
    let dir = backup_dir(binary)?;
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let base = backup_base(binary);
    let prefix = format!("{}.", base);
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(&prefix) && name.ends_with(".bak") {
            out.push(entry.path());
        }
    }
    out.sort();
    Ok(out)
}

pub fn restore_latest(ui: &Ui, binary: &Path) -> Result<PathBuf> {
    let backups = list_backups(binary)?;
    let Some(latest) = backups.last() else {
        bail!("没有找到可恢复的备份: {}", binary.display());
    };
    fs::copy(latest, binary)
        .with_context(|| format!("恢复备份失败: {} -> {}", latest.display(), binary.display()))?;
    let _ = fs::set_permissions(binary, fs::Permissions::from_mode(0o755));
    ui.ok(&format!(
        "已从备份恢复: {} -> {}",
        latest.display(),
        binary.display()
    ));
    Ok(latest.clone())
}

pub fn restore_named(ui: &Ui, binary: &Path, name: &str) -> Result<PathBuf> {
    let dir = backup_dir(binary)?;
    let candidate = if Path::new(name).is_absolute() || Path::new(name).exists() {
        PathBuf::from(name)
    } else {
        dir.join(name)
    };
    if !candidate.is_file() {
        bail!("备份文件不存在: {}", candidate.display());
    }
    fs::copy(&candidate, binary)?;
    let _ = fs::set_permissions(binary, fs::Permissions::from_mode(0o755));
    ui.ok(&format!(
        "已从备份恢复: {} -> {}",
        candidate.display(),
        binary.display()
    ));
    Ok(candidate)
}
