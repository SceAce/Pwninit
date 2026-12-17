use crate::backup;
use crate::cli::{filter_symbols, parse_symbol_addr, print_symbols};
use crate::config::Config;
use crate::doctor::{doctor, DoctorOptions};
use crate::elf;
use crate::glibc_aio::{self, build, InstallOptions};
use crate::init::{init_binary, setup, InitOptions};
use crate::interact as ask;
use crate::libc;
use crate::output::Ui;
use crate::patch::{patch_binary, PatchOptions};
use crate::update;
use anyhow::{bail, Context, Result};
use console::style;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub fn choose_installed(cfg: &Config, prompt: &str) -> Result<String> {
    let ids = glibc_aio::installed(cfg)?;
    if ids.is_empty() {
        bail!("本地还没有安装 glibc，请先安装");
    }
    if ids.len() == 1 {
        return Ok(ids[0].clone());
    }
    let idx = ask::fuzzy_select(prompt, &ids)?;
    Ok(ids[idx].clone())
}

pub fn choose_glibc_any(cfg: &Config, prompt: &str, default_query: &str) -> Result<String> {
    let mut items = glibc_aio::installed(cfg).unwrap_or_default();
    if let Ok(avail) = glibc_aio::load_list(cfg) {
        for id in avail {
            if !items.contains(&id) {
                items.push(id);
            }
        }
    }
    if items.is_empty() {
        bail!("没有可用的 glibc 列表，请先运行 `pwninit libc mirror update`");
    }
    let query = ask::input_required(prompt, default_query)?;
    let matches = ask::fuzzy_matches(&items, &query);
    if matches.is_empty() {
        bail!("没有匹配的 glibc: {}", query);
    }
    if matches.len() == 1 {
        return Ok(matches[0].clone());
    }
    let idx = ask::fuzzy_select("请选择 glibc 版本（可输入关键字继续过滤）", &matches)?;
    Ok(matches[idx].clone())
}

pub fn prompt_patch_options(cfg: &Config) -> Result<PatchOptions> {
    let modes = vec![
        "自动识别 libc 文件（只给 libc，自动查找/下载 ld）".to_string(),
        "手动指定 ld + libc".to_string(),
        "扫描整个依赖目录（--libs-dir）".to_string(),
        "从 deb 包或 URL".to_string(),
        "从 Dockerfile".to_string(),
        "指定 glibc 版本（本地或下载）".to_string(),
        "取消".to_string(),
    ];
    let mode = ask::select("请选择 libc 切换方式", &modes)?;
    if mode == 6 {
        bail!("已取消");
    }
    let mut opts = PatchOptions {
        ld: None,
        libc: None,
        extra: Vec::new(),
        libs_dir: None,
        deb: None,
        dockerfile: None,
        context: None,
        glibc: None,
        select: None,
        r#match: None,
        auto_missing: cfg.auto_missing,
        backup: true,
        dry_run: false,
        verify: true,
        rpath: None,
    };
    match mode {
        0 => {
            let libc = ask::input_required("libc 文件路径", "./libc.so.6")?;
            opts.libc = Some(PathBuf::from(libc));
        }
        1 => {
            let ld = ask::input_required("ld 文件路径", "./ld-linux-x86-64.so.2")?;
            let libc = ask::input_required("libc 文件路径", "./libc.so.6")?;
            opts.ld = Some(PathBuf::from(ld));
            opts.libc = Some(PathBuf::from(libc));
            if let Some(extra) = ask::input_optional("额外库路径（空格分隔，留空跳过）", "")?
            {
                opts.extra = extra
                    .split_whitespace()
                    .map(PathBuf::from)
                    .collect::<Vec<_>>();
            }
        }
        2 => {
            let dir = ask::input_required("依赖目录路径", "./libs")?;
            opts.libs_dir = Some(PathBuf::from(dir));
        }
        3 => {
            let deb = ask::input_required("deb 路径或 URL", "")?;
            opts.deb = Some(deb);
        }
        4 => {
            let dockerfile = ask::input_required("Dockerfile 路径", "./Dockerfile")?;
            opts.dockerfile = Some(PathBuf::from(dockerfile));
            if let Some(ctx) =
                ask::input_optional("Docker build context（留空使用 Dockerfile 所在目录）", "")?
            {
                opts.context = Some(PathBuf::from(ctx));
            }
        }
        5 => {
            let id = choose_glibc_any(cfg, "输入 glibc 版本（支持模糊匹配）", "")?;
            opts.glibc = Some(id);
        }
        _ => bail!("无效选择"),
    }
    opts.auto_missing = ask::confirm("自动补齐缺失依赖库?", cfg.auto_missing)?;
    opts.verify = ask::confirm("patch 后执行 ldd 与运行探针验证?", true)?;
    opts.backup = ask::confirm("patch 前创建备份?", true)?;
    opts.dry_run = ask::confirm("只预览不修改（dry-run）?", false)?;
    Ok(opts)
}

fn prompt_init_options() -> Result<InitOptions> {
    let checksec = ask::confirm("运行 checksec?", true)?;
    let no_exp = !ask::confirm("生成 exp.py?", true)?;
    let mut force_exp = false;
    if !no_exp && std::path::Path::new("exp.py").exists() {
        force_exp = ask::confirm("exp.py 已存在，是否覆盖?", false)?;
    }
    let template = if !no_exp {
        ask::input_optional("自定义 exp.py 模板路径（留空使用内置模板）", "")?.map(PathBuf::from)
    } else {
        None
    };
    let remote = if !no_exp {
        Some(ask::input("exp.py 远程地址 host:port", "127.0.0.1:8080")?)
    } else {
        None
    };
    if no_exp {
        force_exp = false;
    }
    Ok(InitOptions {
        no_checksec: !checksec,
        no_exp,
        force_exp,
        template,
        remote,
    })
}

fn menu_init(cfg: &Config, ui: &Ui) -> Result<()> {
    let binary = ask::prompt_binary("二进制路径", "./chall")?;
    let opts = prompt_init_options()?;
    init_binary(cfg, ui, &binary, &opts)
}

fn menu_setup(cfg: &Config, ui: &Ui) -> Result<()> {
    let binary = ask::prompt_binary("二进制路径", "./chall")?;
    let init_opts = prompt_init_options()?;
    let patch_opts = prompt_patch_options(cfg)?;
    setup(cfg, ui, &binary, &init_opts, Some(&patch_opts))
}

fn menu_patch(cfg: &Config, ui: &Ui) -> Result<()> {
    let binary = ask::prompt_binary("二进制路径", "./chall")?;
    let opts = prompt_patch_options(cfg)?;
    patch_binary(cfg, ui, &binary, &opts)
}

fn menu_doctor(cfg: &Config, ui: &Ui) -> Result<()> {
    let binary = ask::prompt_binary("二进制路径", "./chall")?;
    let probe = ask::confirm("执行 2 秒运行探针?", true)?;
    let opts = DoctorOptions {
        no_probe: !probe,
        probe_timeout: None,
    };
    doctor(cfg, ui, &binary, &opts)
}

fn menu_backup(cfg: &Config, ui: &Ui) -> Result<()> {
    let items = vec![
        "列出备份".to_string(),
        "恢复备份".to_string(),
        "返回".to_string(),
    ];
    let choice = ask::select("备份与恢复", &items)?;
    if choice == 2 {
        return Ok(());
    }
    let binary = ask::prompt_binary("二进制路径", "./chall")?;
    match choice {
        0 => {
            let backups = backup::list_backups(&binary)?;
            if backups.is_empty() {
                ui.warn("没有找到备份");
            } else {
                for b in backups {
                    ui.plain(&b.display().to_string());
                }
            }
        }
        1 => {
            let mut backups = backup::list_backups(&binary)?;
            if backups.is_empty() {
                bail!("没有找到可恢复的备份");
            }
            backups.reverse();
            let names: Vec<String> = backups
                .iter()
                .map(|p| {
                    p.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect();
            let idx = ask::fuzzy_select(
                "选择要恢复的备份（默认最新在最前，可输入关键字过滤）",
                &names,
            )?;
            backup::restore_named(ui, &binary, &names[idx])?;
        }
        _ => {}
    }
    let _ = cfg;
    Ok(())
}

fn menu_config(cfg: &mut Config, ui: &Ui) -> Result<()> {
    let items = vec![
        "查看配置".to_string(),
        "设置 glibc-all-in-one 目录".to_string(),
        "设置代理".to_string(),
        "切换 offline".to_string(),
        "切换 auto_missing".to_string(),
        "切换 exec_probe".to_string(),
        "设置 probe_timeout".to_string(),
        "设置 update_repo".to_string(),
        "返回".to_string(),
    ];
    let choice = ask::select("配置管理", &items)?;
    match choice {
        0 => {
            ui.plain(&format!("配置文件: {}", cfg.config_path.display()));
            ui.plain(&format!("数据目录: {}", cfg.data_dir.display()));
            ui.plain(&format!("缓存目录: {}", cfg.cache_dir.display()));
            ui.plain(&format!(
                "glibc-all-in-one: {}",
                cfg.glibc_root
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<未配置>".to_string())
            ));
            ui.plain(&format!(
                "proxy: {}",
                cfg.proxy.as_deref().unwrap_or("<未配置>")
            ));
            ui.plain(&format!("offline: {}", cfg.offline));
            ui.plain(&format!("auto_missing: {}", cfg.auto_missing));
            ui.plain(&format!("exec_probe: {}", cfg.exec_probe));
            ui.plain(&format!("probe_timeout: {}", cfg.probe_timeout));
            ui.plain(&format!("update_repo: {}", cfg.update_repo));
        }
        1 => {
            let value = ask::input_required("glibc-all-in-one 目录", "")?;
            cfg.set_value("glibc_root", &value)?;
            ui.ok("已保存 glibc_root");
        }
        2 => {
            let value = ask::input_optional("代理地址（留空清除）", "")?;
            cfg.set_value("proxy", value.as_deref().unwrap_or(""))?;
            ui.ok("已保存 proxy");
        }
        3 => {
            let v = !cfg.offline;
            cfg.set_value("offline", if v { "true" } else { "false" })?;
            ui.ok(&format!("offline = {}", v));
        }
        4 => {
            let v = !cfg.auto_missing;
            cfg.set_value("auto_missing", if v { "true" } else { "false" })?;
            ui.ok(&format!("auto_missing = {}", v));
        }
        5 => {
            let v = !cfg.exec_probe;
            cfg.set_value("exec_probe", if v { "true" } else { "false" })?;
            ui.ok(&format!("exec_probe = {}", v));
        }
        6 => {
            let value = ask::input("probe_timeout（秒）", &cfg.probe_timeout.to_string())?;
            cfg.set_value("probe_timeout", &value)?;
            ui.ok("已保存 probe_timeout");
        }
        7 => {
            let value = ask::input("GitHub owner/repo", &cfg.update_repo)?;
            cfg.set_value("update_repo", &value)?;
            ui.ok("已保存 update_repo");
        }
        _ => {}
    }
    Ok(())
}

fn menu_libc(cfg: &Config, ui: &Ui) -> Result<()> {
    loop {
        let items = vec![
            "更新镜像包列表（mirror update）".to_string(),
            "查看/搜索可用版本".to_string(),
            "安装 glibc（支持模糊匹配）".to_string(),
            "查看本地已安装".to_string(),
            "删除本地已安装".to_string(),
            "识别未知 libc".to_string(),
            "按符号地址反查 glibc 版本（libc.rip）".to_string(),
            "搜索 libc 符号 / 字符串".to_string(),
            "比较两个 libc".to_string(),
            "编译 glibc（Docker / 宿主机）".to_string(),
            "导入已有 glibc-all-in-one 目录并建立索引".to_string(),
            "返回".to_string(),
        ];
        let choice = match ask::select("glibc 管理", &items) {
            Ok(c) => c,
            Err(_) => return Ok(()),
        };
        if choice == items.len() - 1 {
            return Ok(());
        }
        match choice {
            0 => glibc_aio::mirror_update(cfg, ui)?,
            1 => {
                let q = ask::input("版本关键字（留空列出全部）", "")?;
                let ids = if q.trim().is_empty() {
                    glibc_aio::load_list(cfg)?
                } else {
                    glibc_aio::search_versions(cfg, &q)?
                };
                if ids.is_empty() {
                    ui.warn("没有匹配的版本");
                } else {
                    for id in &ids {
                        ui.plain(id);
                    }
                    ui.plain(&format!("[*] {} result(s)", ids.len()));
                }
            }
            2 => {
                let id = choose_glibc_any(cfg, "要安装的 glibc 版本（支持模糊匹配）", "")?;
                let dbg = ask::confirm("下载 debug symbols (libc6-dbg)?", true)?;
                let keep_deb = ask::confirm("保留 .deb 文件?", false)?;
                let mirror = ask::input_optional(
                    &format!(
                        "指定镜像（tuna/ustc/ubuntu-archive/old-releases，留空自动{}）",
                        cfg.mirror
                            .as_ref()
                            .map(|m| format!("，当前配置 {}", m))
                            .unwrap_or_default()
                    ),
                    "",
                )?;
                let opts = InstallOptions {
                    mirror: mirror.as_deref().or(cfg.mirror.as_deref()),
                    no_dbg: !dbg,
                    keep_deb,
                    select: None,
                };
                let path = glibc_aio::install(cfg, ui, &id, &opts)?;
                ui.ok(&format!("安装完成: {}", path.display()));
            }
            3 => {
                let ids = glibc_aio::installed(cfg)?;
                if ids.is_empty() {
                    ui.plain("[*] 本地还没有安装 glibc");
                } else {
                    for id in &ids {
                        ui.plain(id);
                    }
                    ui.plain(&format!("[*] {} installed", ids.len()));
                }
            }
            4 => {
                let id = choose_installed(cfg, "选择要删除的 glibc")?;
                glibc_aio::remove(cfg, &id, None)?;
                ui.ok(&format!("已删除: {}", id));
            }
            5 => {
                let path = ask::prompt_binary("libc 文件路径", "./libc.so.6")?;
                match libc::identify(cfg, &path, cfg.offline)? {
                    Some(result) => {
                        ui.plain(&format!("Method:    {}", result.method));
                        ui.plain(&format!("Version:   {}", result.id));
                        if let Some(bid) = result.buildid {
                            ui.plain(&format!("BuildID:   {}", bid));
                        }
                        if ask::confirm("是否安装该版本 glibc?", false)? {
                            let opts = InstallOptions {
                                mirror: cfg.mirror.as_deref(),
                                no_dbg: true,
                                keep_deb: false,
                                select: None,
                            };
                            glibc_aio::install(cfg, ui, &result.id, &opts)?;
                        }
                    }
                    None => ui.warn("无法识别该 libc 版本"),
                }
            }
            6 => {
                let input = ask::input_required(
                    "符号地址（格式 name=0xADDR，多个用空格分隔，例如 system=0x58750 puts=0x80970）",
                    "",
                )?;
                let mut symbols: BTreeMap<String, u64> = BTreeMap::new();
                for arg in input.split_whitespace() {
                    let (name, addr) = parse_symbol_addr(arg)?;
                    symbols.insert(name, addr);
                }
                let tol = ask::input("容差字节数（本地匹配，默认 0）", "0")?;
                let tol: u64 = tol.parse().context("容差必须是整数")?;
                let mut candidates: Vec<String> = Vec::new();
                if !cfg.offline {
                    match libc::libc_rip_find_symbols(cfg, &symbols) {
                        Ok(ids) => {
                            ui.plain("[Online (libc.rip)]");
                            for id in ids {
                                let normalized =
                                    id.strip_prefix("libc6_").unwrap_or(&id).to_string();
                                ui.plain(&format!("  {}", normalized));
                                if !candidates.contains(&normalized) {
                                    candidates.push(normalized);
                                }
                            }
                        }
                        Err(e) => ui.warn(&format!("libc.rip 查询失败: {}", e)),
                    }
                }
                let local = libc::search_local_symbols(cfg, &symbols, tol)?;
                if !local.is_empty() {
                    ui.plain("[Local symdb]");
                    for m in local {
                        ui.plain(&format!(
                            "  {}  ({} symbol(s) matched)",
                            m.id, m.match_count
                        ));
                        if !candidates.contains(&m.id) {
                            candidates.push(m.id);
                        }
                    }
                }
                if candidates.is_empty() {
                    ui.warn("没有找到匹配的 glibc 版本");
                } else if ask::confirm("是否安装其中一个匹配的 glibc?", false)? {
                    let idx = if candidates.len() == 1 {
                        0
                    } else {
                        ask::fuzzy_select("选择要安装的 glibc", &candidates)?
                    };
                    let opts = InstallOptions {
                        mirror: cfg.mirror.as_deref(),
                        no_dbg: true,
                        keep_deb: false,
                        select: None,
                    };
                    glibc_aio::install(cfg, ui, &candidates[idx], &opts)?;
                }
            }
            7 => {
                let target =
                    ask::input_required("libc 文件路径或已安装版本/关键字", "./libc.so.6")?;
                let kind = vec!["搜索符号".to_string(), "搜索字符串".to_string()];
                let kind_idx = ask::select("选择搜索类型", &kind)?;
                if kind_idx == 0 {
                    let (name, syms) = libc::load_symbols_from_target(cfg, &target, None)?;
                    let pattern = ask::input_optional(
                        "符号名或 glob（留空列出全部，如 system 或 *exec*）",
                        "",
                    )?;
                    let ends = ask::input_optional("地址末位过滤（十六进制，留空跳过）", "")?;
                    let filtered = filter_symbols(syms, pattern.as_deref(), ends.as_deref())?;
                    ui.info(&format!("目标: {}", name));
                    print_symbols(ui, &filtered)?;
                } else {
                    let path = if std::path::Path::new(&target).is_file() {
                        std::path::PathBuf::from(&target)
                    } else {
                        let dir = glibc_aio::find_installed(cfg, &target, None)?;
                        glibc_aio::deb::find_libc(&dir)
                            .ok_or_else(|| anyhow::anyhow!("找不到 libc 文件"))?
                    };
                    let pattern = ask::input_required("字符串正则", "/bin/sh")?;
                    let matches = elf::search_strings(&path, &pattern)?;
                    for m in &matches {
                        ui.plain(&format!("  {:#010x}  {}", m.offset, m.value));
                    }
                    ui.plain(&format!("[*] {} match(es)", matches.len()));
                }
            }
            8 => {
                let a = ask::input_required("第一个 libc 路径或已安装版本", "")?;
                let b = ask::input_required("第二个 libc 路径或已安装版本", "")?;
                let a_path = crate::cli::target_libc_path(cfg, &a, None)?;
                let b_path = crate::cli::target_libc_path(cfg, &b, None)?;
                let report = libc::diff(&a_path, &b_path)?;
                for s in &report.added {
                    ui.plain(&format!("+ {:016x} {} {}", s.addr, s.sym_type, s.name));
                }
                for s in &report.removed {
                    ui.plain(&format!("- {:016x} {} {}", s.addr, s.sym_type, s.name));
                }
                for c in &report.changed {
                    ui.plain(&format!("~ {}: {:#x} -> {:#x}", c.name, c.old, c.new));
                }
                for sd in &report.security_diff {
                    ui.plain(&format!("! {}", sd));
                }
            }
            9 => {
                let version = ask::input_required("glibc 版本（如 2.39）", "")?;
                let archs = vec!["amd64".to_string(), "i686".to_string()];
                let arch_idx = ask::select("目标架构", &archs)?;
                let use_docker = ask::confirm("使用 Docker 编译?", true)?;
                let image = if use_docker {
                    ask::input_optional("Docker 镜像（留空自动选择）", "")?
                } else {
                    None
                };
                let prefix = ask::input_optional("输出目录（留空使用默认 data 目录）", "")?
                    .map(PathBuf::from);
                let out = build::build(
                    cfg,
                    ui,
                    &version,
                    &archs[arch_idx],
                    image.as_deref(),
                    prefix.as_deref().and_then(|p| p.to_str()),
                    !use_docker,
                )?;
                ui.ok(&format!("编译完成: {}", out));
            }
            10 => {
                let root = ask::input_required("已有 glibc-all-in-one 目录", "")?;
                let count = glibc_aio::index_existing_root(cfg, ui, &PathBuf::from(root))?;
                ui.ok(&format!("已索引 {} 个 glibc 版本", count));
            }
            _ => {}
        }
    }
}

fn menu_update(cfg: &Config, ui: &Ui) -> Result<()> {
    update::update(cfg, ui, true)
}

pub fn run_interactive(cfg: &mut Config, ui: &Ui) -> Result<()> {
    if !ask::can_prompt() {
        bail!("交互模式需要终端（TTY）");
    }
    println!();
    println!(
        "{}",
        style("  pwninit interactive  ").cyan().bold().reverse()
    );
    println!(
        "{}",
        style("CTF pwn challenge initializer & glibc toolkit").dim()
    );
    println!();
    loop {
        let glibc_root = cfg
            .glibc_root
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<未配置>".to_string());
        let items = vec![
            "初始化题目（init）".to_string(),
            "一键初始化 + 切换 libc（setup）".to_string(),
            "切换 libc（patch）".to_string(),
            format!("glibc 管理  [{}]", glibc_root),
            "诊断二进制（doctor）".to_string(),
            "备份与恢复".to_string(),
            "配置".to_string(),
            "检查更新".to_string(),
            "退出".to_string(),
        ];
        let choice = match ask::select(
            &format!("请选择操作（pwninit {}）", env!("CARGO_PKG_VERSION")),
            &items,
        ) {
            Ok(c) => c,
            Err(_) => break,
        };
        if choice == items.len() - 1 {
            break;
        }
        let result = match choice {
            0 => menu_init(cfg, ui),
            1 => menu_setup(cfg, ui),
            2 => menu_patch(cfg, ui),
            3 => menu_libc(cfg, ui),
            4 => menu_doctor(cfg, ui),
            5 => menu_backup(cfg, ui),
            6 => menu_config(cfg, ui),
            7 => menu_update(cfg, ui),
            _ => Ok(()),
        };
        if let Err(e) = result {
            ui.warn(&format!("操作失败: {:#}", e));
            let _ = ask::input_optional("按回车返回主菜单", "");
        }
    }
    println!("{}", style("bye").dim());
    Ok(())
}
