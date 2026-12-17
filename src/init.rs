use crate::config::Config;
use crate::elf;
use crate::output::Ui;
use anyhow::{Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct InitOptions {
    pub no_checksec: bool,
    pub no_exp: bool,
    pub force_exp: bool,
    pub template: Option<std::path::PathBuf>,
    pub remote: Option<String>,
}

fn python_escape(input: &str) -> String {
    let mut out = String::new();
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn split_remote(remote: &str) -> (String, u16) {
    if let Some((host, port)) = remote.rsplit_once(':') {
        if let Ok(p) = port.parse::<u16>() {
            return (host.to_string(), p);
        }
    }
    (remote.to_string(), 8080)
}

pub fn init_binary(_cfg: &Config, ui: &Ui, binary: &Path, opts: &InitOptions) -> Result<()> {
    elf::ensure_elf(binary)?;
    let mode = fs::metadata(binary)?.permissions().mode();
    fs::set_permissions(binary, fs::Permissions::from_mode(mode | 0o111))?;
    ui.ok(&format!("已设置可执行权限: {}", binary.display()));

    let mut json_out = serde_json::Map::new();
    json_out.insert(
        "binary".to_string(),
        serde_json::Value::String(binary.display().to_string()),
    );

    if !opts.no_checksec {
        let sec = elf::checksec(binary)?;
        if ui.json {
            json_out.insert("checksec".to_string(), serde_json::to_value(&sec)?);
        } else {
            ui.plain(&format!("checksec: {}", binary.display()));
            for line in sec.display_lines() {
                ui.plain(&line);
            }
        }
    }

    if !opts.no_exp {
        let output = Path::new("exp.py");
        if output.exists() && !opts.force_exp {
            ui.warn("exp.py 已存在，已跳过（使用 --force-exp 覆盖）。");
        } else {
            let arch = elf::arch_of(binary)?;
            let template = match &opts.template {
                Some(path) => fs::read_to_string(path)
                    .with_context(|| format!("读取模板失败: {}", path.display()))?,
                None => include_str!("../templates/exp.py").to_string(),
            };
            let escaped = python_escape(&binary.display().to_string());
            let remote = opts.remote.as_deref().unwrap_or("127.0.0.1:8080");
            let (host, port) = split_remote(remote);
            let content = template
                .replace("{{BINARY}}", &escaped)
                .replace("{{ARCH}}", &arch)
                .replace("{{REMOTE_HOST}}", &host)
                .replace("{{REMOTE_PORT}}", &port.to_string());
            fs::write(output, content)?;
            let _ = fs::set_permissions(output, fs::Permissions::from_mode(0o755));
            ui.ok("已生成 exp.py");
        }
    }

    if ui.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(json_out))?
        );
    }
    Ok(())
}

pub fn setup(
    cfg: &Config,
    ui: &Ui,
    binary: &Path,
    init_opts: &InitOptions,
    patch_opts: Option<&crate::patch::PatchOptions>,
) -> Result<()> {
    init_binary(cfg, ui, binary, init_opts)?;
    if let Some(patch_opts) = patch_opts {
        crate::patch::patch_binary(cfg, ui, binary, patch_opts)?;
    } else {
        ui.info("未指定 libc patch 参数，仅完成初始化。");
    }
    ui.ok("完成。");
    Ok(())
}
