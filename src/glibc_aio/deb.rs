use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use std::fs;
use std::io::{Cursor, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use tempfile::TempDir;

fn parse_ar(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    if data.len() < 8 || &data[0..8] != b"!<arch>\n" {
        bail!("不是有效的 ar 归档（deb）");
    }
    let mut entries = Vec::new();
    let mut pos = 8usize;
    while pos + 60 <= data.len() {
        let header = &data[pos..pos + 60];
        let name_raw = String::from_utf8_lossy(&header[0..16]);
        let name = name_raw.trim().trim_end_matches('/').to_string();
        let size_str = String::from_utf8_lossy(&header[48..58]);
        let size: usize = size_str.trim().parse().unwrap_or(0);
        pos += 60;
        if pos + size > data.len() {
            break;
        }
        let content = data[pos..pos + size].to_vec();
        entries.push((name, content));
        pos += size;
        if size % 2 == 1 {
            pos += 1;
        }
    }
    Ok(entries)
}

fn decompress_tar(name: &str, data: &[u8]) -> Result<Vec<u8>> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".xz") {
        let mut out = Vec::new();
        lzma_rs::xz_decompress(&mut Cursor::new(data), &mut out)
            .map_err(|e| anyhow!("xz 解压失败: {:?}", e))?;
        return Ok(out);
    }
    if lower.ends_with(".gz") {
        let mut out = Vec::new();
        GzDecoder::new(Cursor::new(data))
            .read_to_end(&mut out)
            .context("gz 解压失败")?;
        return Ok(out);
    }
    if lower.ends_with(".zst") || lower.ends_with(".zstd") {
        let mut out = Vec::new();
        let mut decoder =
            zstd::stream::read::Decoder::new(Cursor::new(data)).context("zstd 解压失败")?;
        decoder.read_to_end(&mut out).context("zstd 读取失败")?;
        return Ok(out);
    }
    if lower.ends_with(".tar") {
        return Ok(data.to_vec());
    }
    // 未知后缀：按 zstd / 原始 tar 依次尝试
    let mut out = Vec::new();
    if let Ok(mut decoder) = zstd::stream::read::Decoder::new(Cursor::new(data)) {
        if decoder.read_to_end(&mut out).is_ok() && !out.is_empty() {
            return Ok(out);
        }
    }
    Ok(data.to_vec())
}

fn safe_relative(path: &Path) -> bool {
    path.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn remove_any(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_dir() {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

fn copy_resolved(src: &Path, dst: &Path, tmp_root: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let link = fs::read_link(src)?;
        let mapped = if link.is_absolute() {
            tmp_root.join(link.strip_prefix("/").unwrap_or(&link))
        } else {
            src.parent()
                .map(|p| p.join(&link))
                .unwrap_or_else(|| link.clone())
        };
        if !mapped.exists() {
            return Ok(());
        }
        let real = fs::canonicalize(&mapped).unwrap_or(mapped);
        // 避免解引用到临时根目录之外
        if !real.starts_with(tmp_root) {
            return Ok(());
        }
        return copy_resolved(&real, dst, tmp_root);
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_resolved(&entry.path(), &dst.join(entry.file_name()), tmp_root)?;
        }
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    remove_any(dst);
    fs::copy(src, dst)
        .with_context(|| format!("复制文件失败: {} -> {}", src.display(), dst.display()))?;
    let perms = meta.permissions();
    let _ = fs::set_permissions(dst, fs::Permissions::from_mode(perms.mode() & 0o7777));
    Ok(())
}

fn copy_root_children(root: &Path, out_dir: &Path, tmp_root: &Path) -> Result<bool> {
    if !root.is_dir() {
        return Ok(false);
    }
    fs::create_dir_all(out_dir)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let src = entry.path();
        let dst = out_dir.join(entry.file_name());
        copy_resolved(&src, &dst, tmp_root)?;
    }
    Ok(true)
}

/// 解包 .deb，提取 glibc 相关目录到 out_dir，布局兼容 glibc-aio v2。
pub fn extract_deb(deb_path: &Path, out_dir: &Path) -> Result<()> {
    let data =
        fs::read(deb_path).with_context(|| format!("读取 deb 失败: {}", deb_path.display()))?;
    let entries = parse_ar(&data)?;
    let Some((name, content)) = entries
        .iter()
        .find(|(name, _)| name.starts_with("data.tar"))
    else {
        bail!("deb 中找不到 data.tar.*: {}", deb_path.display());
    };
    let tar_bytes = decompress_tar(name, content)?;
    let tmp = TempDir::new().context("创建临时解包目录失败")?;
    let root = tmp.path();

    let mut archive = tar::Archive::new(Cursor::new(&tar_bytes));
    for entry in archive.entries().context("读取 tar 条目失败")? {
        let mut entry = entry?;
        let path = entry.path().context("读取 tar 路径失败")?.into_owned();
        if !safe_relative(&path) {
            continue;
        }
        let _ = entry.unpack_in(root);
    }

    fs::create_dir_all(out_dir)?;
    let roots = [
        "lib",
        "lib32",
        "usr/lib",
        "usr/lib32",
        "usr/lib/debug/lib",
        "usr/lib/debug/lib32",
    ];
    let mut found = false;
    for rel in roots {
        let root_path = root.join(rel);
        if copy_root_children(&root_path, out_dir, root)? {
            found = true;
        }
    }
    let buildid = root.join("usr/lib/debug/.build-id");
    if buildid.is_dir() {
        copy_resolved(&buildid, &out_dir.join(".build-id"), root)?;
        found = true;
    }
    if !found {
        bail!("deb 中未找到库文件: {}", deb_path.display());
    }
    Ok(())
}

/// 从目录中递归查找已安装的 libc / ld 文件。
pub fn find_file_recursive(dir: &Path, predicate: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() || e.path().is_symlink())
        .filter(|e| e.file_name().to_str().map(&predicate).unwrap_or(false))
        .filter(|e| e.path().exists())
        .map(|e| e.into_path())
        .collect();
    found.sort();
    found.into_iter().next()
}

pub fn is_ld_name(name: &str) -> bool {
    (name.starts_with("ld-linux") || (name.starts_with("ld-") && name.contains(".so")))
        && !is_libc_name(name)
}

pub fn is_libc_name(name: &str) -> bool {
    name == "libc.so.6"
        || name.starts_with("libc-") && name.contains(".so")
        || name.starts_with("libc.so.")
}

pub fn find_libc(dir: &Path) -> Option<PathBuf> {
    // 优先标准名 libc.so.6
    let preferred = find_file_recursive(dir, |n| n == "libc.so.6");
    if preferred.is_some() {
        return preferred;
    }
    find_file_recursive(dir, is_libc_name)
}

pub fn find_ld(dir: &Path, default_ld: &str) -> Option<PathBuf> {
    let preferred = find_file_recursive(dir, |n| n == default_ld);
    if preferred.is_some() {
        return preferred;
    }
    find_file_recursive(dir, is_ld_name)
}
