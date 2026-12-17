use crate::backup;
use crate::config::Config;
use crate::elf;
use crate::glibc_aio::{self, deb, InstallOptions};
use crate::output::Ui;
use crate::resolve;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[derive(Debug, Clone)]
pub struct PatchOptions {
    pub ld: Option<PathBuf>,
    pub libc: Option<PathBuf>,
    pub extra: Vec<PathBuf>,
    pub libs_dir: Option<PathBuf>,
    pub deb: Option<String>,
    pub dockerfile: Option<PathBuf>,
    pub context: Option<PathBuf>,
    pub glibc: Option<String>,
    pub select: Option<usize>,
    pub r#match: Option<String>,
    pub auto_missing: bool,
    pub backup: bool,
    pub dry_run: bool,
    pub verify: bool,
    pub rpath: Option<String>,
}

impl PatchOptions {
    pub fn mode_count(&self) -> usize {
        let mut n = 0;
        if self.ld.is_some() || self.libc.is_some() {
            n += 1;
        }
        if self.libs_dir.is_some() {
            n += 1;
        }
        if self.deb.is_some() {
            n += 1;
        }
        if self.dockerfile.is_some() {
            n += 1;
        }
        if self.glibc.is_some() {
            n += 1;
        }
        n
    }
}

fn safe_copy_file(src: &Path, dest: &Path) -> Result<()> {
    if !src.is_file() {
        bail!("文件不存在或不是普通文件: {}", src.display());
    }
    let src_real = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    if dest.exists() {
        if let Ok(dest_real) = fs::canonicalize(dest) {
            if dest_real == src_real {
                return Ok(());
            }
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::symlink_metadata(dest).is_ok() {
        let _ = fs::remove_file(dest);
    }
    fs::copy(&src_real, dest)
        .with_context(|| format!("复制失败: {} -> {}", src_real.display(), dest.display()))?;
    let _ = fs::set_permissions(dest, fs::Permissions::from_mode(0o755));
    Ok(())
}

fn clear_dir(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        fs::create_dir_all(dir)?;
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

fn copy_dir_filtered(src: &Path, dst: &Path, skip_debug: bool) -> Result<()> {
    if !src.is_dir() {
        bail!("不是目录: {}", src.display());
    }
    fs::create_dir_all(dst)?;
    for entry in walkdir::WalkDir::new(src)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let rel = entry.path().strip_prefix(src)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        if skip_debug && rel.components().any(|c| c.as_os_str() == ".debug") {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&target).is_ok() {
                let _ = fs::remove_file(&target);
            }
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn looks_like_libc(path: &Path) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name == "libc.so.6" || name.starts_with("libc-") || name.starts_with("libc.so.") {
        return true;
    }
    if let Ok(bytes) = fs::read(path) {
        let text = String::from_utf8_lossy(&bytes);
        return text.contains("GNU C Library");
    }
    false
}

fn looks_like_ld(path: &Path) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name.starts_with("ld-linux") || (name.starts_with("ld-") && name.contains(".so")) {
        return true;
    }
    if let Ok(bytes) = fs::read(path) {
        let text = String::from_utf8_lossy(&bytes);
        return text.contains("GNU ld.so") || text.contains("/ld-linux");
    }
    false
}

fn build_rpath(local_libs: &Path) -> String {
    let mut rpath = String::from("$ORIGIN/libs");
    let mut dirs = BTreeSet::new();
    for entry in walkdir::WalkDir::new(local_libs)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() && !entry.path().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if !name.contains(".so") {
            continue;
        }
        let Some(parent) = entry.path().parent() else {
            continue;
        };
        let Ok(rel) = parent.strip_prefix(local_libs) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        dirs.insert(rel.to_string_lossy().to_string());
    }
    for dir in dirs {
        let candidate = format!("$ORIGIN/libs/{}", dir);
        if !rpath.split(':').any(|p| p == candidate) {
            rpath.push(':');
            rpath.push_str(&candidate);
        }
    }
    rpath
}

fn fix_libc_symlink(ui: &Ui, local_libs: &Path, libc_path: &Path) -> Result<()> {
    let libs_real = fs::canonicalize(local_libs)?;
    let libc_real = fs::canonicalize(libc_path)?;
    let Ok(rel) = libc_real.strip_prefix(&libs_real) else {
        ui.warn(&format!(
            "libc 不在 libs 目录内，跳过软链接修复: {}",
            libc_real.display()
        ));
        return Ok(());
    };
    if rel == Path::new("libc.so.6") {
        return Ok(());
    }
    let link = local_libs.join("libc.so.6");
    if fs::symlink_metadata(&link).is_ok() {
        let _ = fs::remove_file(&link);
    }
    std::os::unix::fs::symlink(rel, &link)?;
    ui.debug(&format!("已修复链接: libs/libc.so.6 -> {}", rel.display()));
    Ok(())
}

fn fix_needed_soname_links(ui: &Ui, binary: &Path, local_libs: &Path) -> Result<()> {
    let needed = elf::needed_libs(binary)?;
    let libs_real = fs::canonicalize(local_libs)?;
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in walkdir::WalkDir::new(local_libs)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            files.push((name.to_string(), entry.path().to_path_buf()));
        }
    }
    for soname in needed {
        if !soname.starts_with("lib") || !soname.contains(".so") || soname.contains('/') {
            continue;
        }
        if files.iter().any(|(name, _)| name == &soname) {
            continue;
        }
        let Some((_, candidate)) = files
            .iter()
            .filter(|(name, _)| name.starts_with(&soname))
            .min_by(|a, b| a.0.cmp(&b.0))
        else {
            continue;
        };
        let Ok(real) = fs::canonicalize(candidate) else {
            continue;
        };
        let Ok(rel) = real.strip_prefix(&libs_real) else {
            continue;
        };
        let link = local_libs.join(&soname);
        if fs::symlink_metadata(&link).is_ok() {
            let _ = fs::remove_file(&link);
        }
        std::os::unix::fs::symlink(rel, &link)?;
        ui.debug(&format!("已修复链接: libs/{} -> {}", soname, rel.display()));
    }
    Ok(())
}

fn normalize_permissions(binary: &Path, ld: &Path, local_libs: &Path) -> Result<()> {
    let _ = fs::set_permissions(binary, fs::Permissions::from_mode(0o755));
    if let Ok(meta) = fs::metadata(ld) {
        let mode = meta.permissions().mode() | 0o111;
        let _ = fs::set_permissions(ld, fs::Permissions::from_mode(mode));
    }
    for entry in walkdir::WalkDir::new(local_libs)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                let mode = meta.permissions().mode() | 0o444;
                let _ = fs::set_permissions(entry.path(), fs::Permissions::from_mode(mode));
            }
        }
    }
    Ok(())
}

fn verify_runtime(cfg: &Config, ui: &Ui, binary: &Path, verify: bool) -> Result<()> {
    let mut failed = false;
    if let Some(interp) = elf::interpreter(binary)? {
        let p = Path::new(&interp);
        if !p.exists() {
            ui.warn(&format!("解释器不存在: {}", interp));
            failed = true;
        } else if !p.is_file() {
            ui.warn(&format!("解释器不是普通文件: {}", interp));
            failed = true;
        } else {
            let mode = fs::metadata(p)?.permissions().mode();
            if mode & 0o111 == 0 {
                ui.warn(&format!("解释器没有执行权限: {}", interp));
                failed = true;
            }
        }
    }

    match Command::new("ldd").arg(binary).output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !out.status.success() {
                ui.warn("ldd 检查失败；patch 后的文件可能仍可通过手动 loader 方式运行。");
                failed = true;
            } else if text.contains("not found") {
                ui.warn("仍有依赖库缺失:");
                for line in text.lines().filter(|l| l.contains("not found")) {
                    eprintln!("    {}", line);
                }
                failed = true;
            }
        }
        Err(e) => {
            ui.debug(&format!("无法运行 ldd，跳过: {}", e));
        }
    }

    if verify && cfg.exec_probe {
        match exec_probe(binary, cfg.probe_timeout) {
            ProbeResult::Ok(msg) => ui.debug(&msg),
            ProbeResult::Timeout => {
                ui.debug("执行探针超时；程序可以启动，但没有在限定时间内退出。")
            }
            ProbeResult::ExitFail(msg) => {
                ui.warn(&msg);
                failed = true;
            }
        }
    }

    if failed {
        bail!("patch 已完成，但运行时验证发现问题（可用 --no-verify 跳过验证）");
    }
    Ok(())
}

pub enum ProbeResult {
    Ok(String),
    Timeout,
    ExitFail(String),
}

pub fn exec_probe(binary: &Path, timeout_secs: u64) -> ProbeResult {
    let real = fs::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let mut child = match Command::new(&real)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return ProbeResult::ExitFail(format!(
                "执行探针失败：无法启动 {}: {}",
                real.display(),
                e
            ))
        }
    };
    let start = Instant::now();
    let timeout = Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return ProbeResult::Ok("执行探针通过。".to_string());
                }
                return ProbeResult::ExitFail(format!(
                    "执行探针发现程序异常退出（状态 {}）: {}",
                    status,
                    real.display()
                ));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return ProbeResult::Timeout;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                return ProbeResult::ExitFail(format!("等待探针进程失败: {}", e));
            }
        }
    }
}

fn find_candidate_by_series(
    cfg: &Config,
    libc: &Path,
    arch: &str,
    select: Option<usize>,
    match_substr: Option<&str>,
) -> Result<PathBuf> {
    let series = resolve::glibc_series_from_libc(libc)
        .ok_or_else(|| anyhow::anyhow!("无法从 libc 推断 GLIBC 版本: {}", libc.display()))?;
    let libs_root = cfg.libs_dir()?;
    if !libs_root.is_dir() {
        bail!("glibc libs 目录不存在: {}", libs_root.display());
    }
    let suffix = format!("_{}", arch);
    let mut candidates: Vec<PathBuf> = fs::read_dir(&libs_root)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| {
                        n.contains(&series)
                            && n.ends_with(&suffix)
                            && match_substr.map(|m| n.contains(m)).unwrap_or(true)
                    })
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort();
    if candidates.is_empty() {
        bail!(
            "本地找不到匹配 series={} arch={} 的 glibc，且无法通过 identify 得到版本",
            series,
            arch
        );
    }
    if let Some(n) = select {
        if n == 0 || n > candidates.len() {
            bail!("--select 超出范围（共 {} 个候选）", candidates.len());
        }
        return Ok(candidates[n - 1].clone());
    }
    if candidates.len() > 1 {
        let names: Vec<String> = candidates
            .iter()
            .filter_map(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())
            })
            .collect();
        if crate::interact::can_prompt() {
            let idx = crate::interact::fuzzy_select("匹配到多个本地 glibc 候选，请选择", &names)?;
            return Ok(candidates[idx].clone());
        }
        bail!(
            "匹配到多个本地 glibc 候选，请使用 --select N:\n  {}",
            names.join("\n  ")
        );
    }
    Ok(candidates[0].clone())
}

fn normalize_id(id: &str) -> String {
    id.strip_prefix("libc6_").unwrap_or(id).to_string()
}

fn auto_select_libc_source(
    cfg: &Config,
    ui: &Ui,
    binary: &Path,
    libc: &Path,
    opts: &PatchOptions,
) -> Result<PathBuf> {
    elf::ensure_elf(libc)?;
    let arch = elf::arch_of(binary)?;
    let identified = crate::libc::identify(cfg, libc, cfg.offline).unwrap_or(None);
    if let Some(result) = identified {
        let id = normalize_id(&result.id);
        ui.info(&format!("识别 libc: {} ({})", id, result.method));
        if let Ok(dir) = glibc_aio::find_installed(cfg, &id, opts.select) {
            return Ok(dir);
        }
        if cfg.offline {
            bail!("离线模式下本地未安装 {}，无法自动下载", id);
        }
        let install_opts = InstallOptions {
            mirror: cfg.mirror.as_deref(),
            no_dbg: true,
            keep_deb: false,
            select: opts.select,
        };
        let out = glibc_aio::install(cfg, ui, &id, &install_opts)?;
        return Ok(out);
    }
    ui.warn("无法在线识别 libc 版本，尝试按本地 GLIBC 版本范围匹配。");
    find_candidate_by_series(
        cfg,
        libc,
        elf::deb_arch(&arch),
        opts.select,
        opts.r#match.as_deref(),
    )
}

fn prepare_docker_libs(
    dockerfile: &Path,
    context: Option<&Path>,
    local_libs: &Path,
    ui: &Ui,
) -> Result<()> {
    if !dockerfile.is_file() {
        bail!("Dockerfile 不存在: {}", dockerfile.display());
    }
    let context = match context {
        Some(c) => c.to_path_buf(),
        None => dockerfile
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    if !context.is_dir() {
        bail!("Docker build context 不存在: {}", context.display());
    }
    ui.info(&format!("构建 Docker 镜像: {}", dockerfile.display()));
    let run_build = |host_network: bool| -> Result<std::process::Output> {
        let mut cmd = Command::new("docker");
        cmd.args(["build", "-q"]);
        if host_network {
            cmd.arg("--network=host");
        }
        cmd.arg("-f").arg(dockerfile).arg(&context);
        cmd.output().context("启动 docker 失败")
    };
    let mut output = run_build(false)?;
    if !output.status.success() {
        ui.warn("docker build 默认网络失败，尝试 --network=host 重试");
        output = run_build(true)?;
    }
    if !output.status.success() {
        bail!(
            "docker build 失败: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let image_id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if image_id.is_empty() {
        bail!("docker build 返回空镜像 ID");
    }

    let cid_status = Command::new("docker")
        .args(["create", &image_id])
        .output()
        .context("docker create 失败")?;
    if !cid_status.status.success() {
        bail!(
            "docker create 失败: {}",
            String::from_utf8_lossy(&cid_status.stderr)
        );
    }
    let cid = String::from_utf8_lossy(&cid_status.stdout)
        .trim()
        .to_string();
    let tmp = TempDir::new()?;
    let rootfs = tmp.path().join("rootfs");
    fs::create_dir_all(&rootfs)?;
    let mut copied = false;
    for p in ["/lib", "/lib64", "/usr/lib", "/usr/lib64", "/usr/lib32"] {
        let rel = p.trim_start_matches('/');
        let dest = rootfs.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let status = Command::new("docker")
            .args(["cp", &format!("{}:{}", cid, p)])
            .arg(&dest)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Ok(s) = status {
            if s.success() {
                copied = true;
                ui.debug(&format!("已复制容器路径: {}", p));
            }
        }
    }
    let _ = Command::new("docker")
        .args(["rm", "-f", &cid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !copied {
        bail!("没有从 Docker 镜像中复制到任何库目录");
    }
    clear_dir(local_libs)?;
    copy_dir_filtered(&rootfs, local_libs, false)?;
    Ok(())
}

pub fn patch_binary(cfg: &Config, ui: &Ui, binary: &Path, opts: &PatchOptions) -> Result<()> {
    elf::ensure_elf(binary)?;
    if opts.mode_count() == 0 && crate::interact::can_prompt() {
        let prompted = crate::interactive::prompt_patch_options(cfg)?;
        return patch_binary(cfg, ui, binary, &prompted);
    }
    let modes = opts.mode_count();
    if modes == 0 {
        bail!("未指定 patch 模式：请使用 --libc / --ld --libc / --libs-dir / --deb / --dockerfile / --glibc");
    }
    if modes > 1 {
        bail!("一次只能选择一种 patch 模式");
    }
    if opts.ld.is_some() && opts.libc.is_none() {
        bail!("--ld 需要同时提供 --libc");
    }

    let binary_real = fs::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let binary_dir = binary_real
        .parent()
        .ok_or_else(|| anyhow::anyhow!("无法取得二进制目录"))?
        .to_path_buf();
    let local_libs = binary_dir.join("libs");
    let arch = elf::arch_of(&binary_real)?;
    let deb_arch = elf::deb_arch(&arch).to_string();
    let default_ld = elf::default_ld_name(&arch).to_string();

    if opts.dry_run {
        ui.info(&format!("dry-run: 目标二进制 {}", binary_real.display()));
        ui.info(&format!("dry-run: 本地 libs 目录 {}", local_libs.display()));
        if let Some(ld) = &opts.ld {
            ui.info(&format!("dry-run: 将使用 ld {}", ld.display()));
        }
        if let Some(libc) = &opts.libc {
            ui.info(&format!("dry-run: 将使用 libc {}", libc.display()));
        }
        if let Some(dir) = &opts.libs_dir {
            ui.info(&format!("dry-run: 将扫描依赖目录 {}", dir.display()));
        }
        if let Some(deb) = &opts.deb {
            ui.info(&format!("dry-run: 将处理 deb {}", deb));
        }
        if let Some(df) = &opts.dockerfile {
            ui.info(&format!("dry-run: 将构建 Dockerfile {}", df.display()));
        }
        if let Some(ver) = &opts.glibc {
            ui.info(&format!("dry-run: 将使用 glibc {}", ver));
        }
        return Ok(());
    }

    if let Err(e) = resolve::ensure_patchelf() {
        ui.warn(&e.to_string());
        return Err(e);
    }

    let mut explicit_ld: Option<PathBuf> = None;
    let mut explicit_libc: Option<PathBuf> = None;

    if let (Some(mut ld), Some(mut libc)) = (opts.ld.clone(), opts.libc.clone()) {
        if looks_like_libc(&ld) && looks_like_ld(&libc) {
            ui.warn("--ld 与 --libc 参数顺序疑似写反，已自动调整");
            std::mem::swap(&mut ld, &mut libc);
        }
        if !ld.is_file() {
            bail!("ld 文件不存在: {}", ld.display());
        }
        if !libc.is_file() {
            bail!("libc 文件不存在: {}", libc.display());
        }
        fs::create_dir_all(&local_libs)?;
        let ld_name = ld.file_name().unwrap();
        let libc_name = libc.file_name().unwrap();
        let ld_dest = local_libs.join(ld_name);
        let libc_dest = local_libs.join(libc_name);
        safe_copy_file(&ld, &ld_dest)?;
        safe_copy_file(&libc, &libc_dest)?;
        for extra in &opts.extra {
            if !extra.is_file() {
                bail!("额外库不存在: {}", extra.display());
            }
            let dest = local_libs.join(extra.file_name().unwrap());
            safe_copy_file(extra, &dest)?;
        }
        explicit_ld = Some(ld_dest);
        explicit_libc = Some(libc_dest);
    } else if let Some(dir) = &opts.libs_dir {
        if !dir.is_dir() {
            bail!("依赖目录不存在: {}", dir.display());
        }
        let src_real = fs::canonicalize(dir)?;
        fs::create_dir_all(&local_libs)?;
        let dst_real = fs::canonicalize(&local_libs)?;
        if src_real == dst_real {
            ui.info("依赖目录就是目标 libs 目录，跳过复制");
        } else if dst_real.starts_with(&src_real) || src_real.starts_with(&dst_real) {
            bail!(
                "源目录与目标 libs 目录不能互相包含: {} vs {}",
                src_real.display(),
                dst_real.display()
            );
        } else {
            clear_dir(&local_libs)?;
            copy_dir_filtered(&src_real, &local_libs, false)?;
        }
    } else if let Some(libc_src) = &opts.libc {
        // --libc alone (auto ld)
        if !libc_src.is_file() {
            bail!("libc 文件不存在: {}", libc_src.display());
        }
        let source_dir = auto_select_libc_source(cfg, ui, &binary_real, libc_src, opts)?;
        fs::create_dir_all(&local_libs)?;
        let src_real = fs::canonicalize(&source_dir)?;
        let dst_real = fs::canonicalize(&local_libs)?;
        if src_real != dst_real {
            if dst_real.starts_with(&src_real) || src_real.starts_with(&dst_real) {
                bail!("源 glibc 目录与目标 libs 目录冲突");
            }
            clear_dir(&local_libs)?;
            copy_dir_filtered(&src_real, &local_libs, true)?;
        }
        // 确保使用用户提供的 libc，而不是源目录里可能同名的旧 libc
        let dest = local_libs.join(libc_src.file_name().unwrap());
        safe_copy_file(libc_src, &dest)?;
        explicit_libc = Some(dest);
    } else if let Some(deb_arg) = &opts.deb {
        let deb_path = if deb_arg.starts_with("http://") || deb_arg.starts_with("https://") {
            if cfg.offline {
                bail!("离线模式下无法下载 deb");
            }
            let name = deb_arg
                .rsplit('/')
                .next()
                .unwrap_or("package.deb")
                .split('?')
                .next()
                .unwrap_or("package.deb");
            let cache = cfg.cache_dir.join("debs").join(name);
            if !cache.is_file() {
                ui.info(&format!("下载 deb: {}", deb_arg));
                let client = glibc_aio::http(cfg)?;
                client.download_to(deb_arg, &cache)?;
            }
            cache
        } else {
            let p = PathBuf::from(deb_arg);
            if !p.is_file() {
                bail!("deb 文件不存在: {}", p.display());
            }
            p
        };
        clear_dir(&local_libs)?;
        ui.info(&format!("解包 deb: {}", deb_path.display()));
        deb::extract_deb(&deb_path, &local_libs)?;
    } else if let Some(dockerfile) = &opts.dockerfile {
        prepare_docker_libs(dockerfile, opts.context.as_deref(), &local_libs, ui)?;
    } else if let Some(ver) = &opts.glibc {
        let dir = match glibc_aio::find_installed(cfg, ver, opts.select) {
            Ok(d) => d,
            Err(_) => {
                if cfg.offline {
                    bail!("离线模式下本地未安装 glibc: {}", ver);
                }
                let install_opts = InstallOptions {
                    mirror: cfg.mirror.as_deref(),
                    no_dbg: true,
                    keep_deb: false,
                    select: opts.select,
                };
                glibc_aio::install(cfg, ui, ver, &install_opts)?
            }
        };
        fs::create_dir_all(&local_libs)?;
        let src_real = fs::canonicalize(&dir)?;
        let dst_real = fs::canonicalize(&local_libs)?;
        if src_real != dst_real {
            if dst_real.starts_with(&src_real) || src_real.starts_with(&dst_real) {
                bail!("源 glibc 目录与目标 libs 目录冲突");
            }
            clear_dir(&local_libs)?;
            copy_dir_filtered(&src_real, &local_libs, true)?;
        }
    }

    let libc_path = match explicit_libc {
        Some(p) => p,
        None => deb::find_libc(&local_libs)
            .ok_or_else(|| anyhow::anyhow!("libs 目录中找不到 libc: {}", local_libs.display()))?,
    };
    let ld_path = match explicit_ld {
        Some(p) => p,
        None => deb::find_ld(&local_libs, &default_ld).ok_or_else(|| {
            anyhow::anyhow!(
                "libs 目录中找不到动态解释器 {}（或其变体）: {}",
                default_ld,
                local_libs.display()
            )
        })?,
    };

    if opts.auto_missing || cfg.auto_missing {
        let _ =
            resolve::resolve_missing(cfg, ui, &binary_real, &local_libs, &libc_path, &deb_arch)?;
    }

    fix_libc_symlink(ui, &local_libs, &libc_path)?;
    fix_needed_soname_links(ui, &binary_real, &local_libs)?;

    let rpath = opts
        .rpath
        .clone()
        .unwrap_or_else(|| build_rpath(&local_libs));
    normalize_permissions(&binary_real, &ld_path, &local_libs)?;

    ui.info(&format!("目标二进制: {}", binary_real.display()));
    ui.info(&format!("LD: {}", ld_path.display()));
    ui.info(&format!("LIBC: {}", libc_path.display()));
    ui.info(&format!("RPATH: {}", rpath));

    if opts.backup {
        let _ = backup::create_backup(ui, &binary_real, "patch")?;
    }

    let status = Command::new("patchelf")
        .arg("--set-interpreter")
        .arg(&ld_path)
        .arg("--force-rpath")
        .arg("--set-rpath")
        .arg(&rpath)
        .arg(&binary_real)
        .status()
        .context("运行 patchelf 失败")?;
    if !status.success() {
        bail!("patchelf 执行失败");
    }
    normalize_permissions(&binary_real, &ld_path, &local_libs)?;

    if opts.verify {
        verify_runtime(cfg, ui, &binary_real, true)?;
    }
    ui.ok(&format!("patch 完成: {}", binary_real.display()));
    Ok(())
}
