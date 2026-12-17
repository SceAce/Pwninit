use crate::config::Config;
use crate::elf;
use crate::output::Ui;
use crate::patch::{exec_probe, ProbeResult};
use anyhow::{bail, Result};
use serde::Serialize;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct DoctorOptions {
    pub no_probe: bool,
    pub probe_timeout: Option<u64>,
}

#[derive(Debug, Serialize)]
struct DoctorReport {
    binary: String,
    interpreter: Option<String>,
    rpath: Option<String>,
    runpath: Option<String>,
    noexec_mount: bool,
    ldd_ok: bool,
    ldd_missing: Vec<String>,
    probe: String,
    ok: bool,
}

fn mount_noexec(binary: &Path) -> bool {
    let Ok(path) = fs::canonicalize(binary) else {
        return false;
    };
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return false;
    };
    let mut best_len = 0usize;
    let mut is_noexec = false;
    let path_str = path.to_string_lossy();
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let _dev = fields.next();
        let Some(mount) = fields.next() else { continue };
        let _fs = fields.next();
        let Some(opts) = fields.next() else { continue };
        let mount = mount.replace("\\040", " ");
        let prefix_ok = path_str == mount
            || path_str.starts_with(&format!("{}/", mount.trim_end_matches('/')))
            || mount == "/";
        if prefix_ok && mount.len() >= best_len {
            best_len = mount.len();
            is_noexec = opts.split(',').any(|o| o == "noexec");
        }
    }
    is_noexec
}

pub fn doctor(cfg: &Config, ui: &Ui, binary: &Path, opts: &DoctorOptions) -> Result<()> {
    elf::ensure_elf(binary)?;
    let interpreter = elf::interpreter(binary)?;
    let (rpath, runpath) = elf::rpaths(binary)?;
    let noexec = mount_noexec(binary);
    let mut missing = Vec::new();
    let mut ldd_ok = true;

    match Command::new("ldd").arg(binary).output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !out.status.success() {
                ldd_ok = false;
            }
            for line in text.lines() {
                if line.contains("not found") {
                    missing.push(line.trim().to_string());
                    ldd_ok = false;
                }
            }
        }
        Err(e) => {
            ldd_ok = false;
            ui.debug(&format!("无法运行 ldd: {}", e));
        }
    }

    let timeout = opts.probe_timeout.unwrap_or(cfg.probe_timeout);
    let mut probe_msg = "disabled".to_string();
    let mut probe_ok = true;
    if !opts.no_probe {
        match exec_probe(binary, timeout) {
            ProbeResult::Ok(msg) => probe_msg = msg,
            ProbeResult::Timeout => probe_msg = "timeout (程序可启动)".to_string(),
            ProbeResult::ExitFail(msg) => {
                probe_msg = msg;
                probe_ok = false;
            }
        }
    }

    let mut ok = probe_ok && ldd_ok && !noexec;
    if let Some(interp) = &interpreter {
        let p = Path::new(interp);
        if !p.exists() {
            ok = false;
        } else if let Ok(meta) = fs::metadata(p) {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                ok = false;
            }
        } else {
            ok = false;
        }
    }

    let report = DoctorReport {
        binary: binary.display().to_string(),
        interpreter: interpreter.clone(),
        rpath: rpath.clone(),
        runpath: runpath.clone(),
        noexec_mount: noexec,
        ldd_ok,
        ldd_missing: missing.clone(),
        probe: probe_msg.clone(),
        ok,
    };

    if ui.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        ui.info(&format!("诊断目标: {}", binary.display()));
        ui.info(&format!(
            "解释器: {}",
            interpreter.as_deref().unwrap_or("<无>")
        ));
        ui.info(&format!("RPATH: {}", rpath.as_deref().unwrap_or("<空>")));
        ui.info(&format!(
            "RUNPATH: {}",
            runpath.as_deref().unwrap_or("<空>")
        ));
        if noexec {
            ui.warn("当前文件系统以 noexec 挂载，禁止直接执行。");
        } else {
            ui.info("挂载选项: 未发现 noexec");
        }
        if let Some(interp) = &interpreter {
            let p = Path::new(interp);
            if !p.exists() {
                ui.warn(&format!("解释器不存在: {}", interp));
            } else if let Ok(meta) = fs::metadata(p) {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 == 0 {
                    ui.warn(&format!("解释器没有执行权限: {}", interp));
                }
            }
        }
        if ldd_ok {
            ui.info("ldd 检查: 通过");
        } else {
            ui.warn("ldd 检查发现问题:");
            for m in &missing {
                ui.warn(&format!("  {}", m));
            }
        }
        if opts.no_probe {
            ui.info("执行探针: 已跳过");
        } else if probe_ok {
            ui.info(&format!("执行探针: {}", probe_msg));
        } else {
            ui.warn(&format!("执行探针: {}", probe_msg));
        }
    }

    if !ok {
        bail!("诊断结果：运行时检查发现问题。");
    }
    if !ui.json {
        ui.ok("诊断结果：运行时检查通过。");
    }
    Ok(())
}
