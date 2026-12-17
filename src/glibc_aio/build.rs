use crate::config::Config;
use crate::net::require_network;
use crate::output::Ui;
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use std::fs;
use std::process::Command;

fn toolchain_image(version: &str) -> &'static str {
    let (maj, min) = parse_version(version).unwrap_or((2, 39));
    match (maj, min) {
        (2, 19) => "ubuntu:14.04",
        (2, 23..=27) => "ubuntu:16.04",
        (2, 28..=29) => "ubuntu:18.04",
        (2, 30..=34) => "ubuntu:20.04",
        // glibc 2.38/2.39 在 Ubuntu 24.04 的 GCC 13 下会触发 syslog always_inline 编译错误
        (2, 35..=39) => "ubuntu:22.04",
        _ => "ubuntu:24.04",
    }
}

fn parse_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor_part = parts.next()?;
    let digits: String = minor_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let minor = digits.parse().ok()?;
    Some((major, minor))
}

fn validate_version(version: &str) -> Result<String> {
    if version
        .chars()
        .any(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'))
    {
        bail!("非法的 glibc 版本: {}", version);
    }
    let Some((maj, min)) = parse_version(version) else {
        bail!("无法解析 glibc 版本: {}", version);
    };
    Ok(format!("{}.{}", maj, min))
}

fn source_url(version: &str) -> String {
    format!(
        "https://mirrors.ustc.edu.cn/gnu/libc/glibc-{}.tar.gz",
        version
    )
}

fn build_script(version: &str, arch: &str) -> Result<String> {
    let ver = validate_version(version)?;
    let host_args = if arch == "i686" {
        "--host=i686-linux-gnu --build=i686-linux-gnu CC=\"gcc -m32\" CXX=\"g++ -m32\""
    } else if arch == "amd64" {
        ""
    } else {
        bail!("不支持的构建架构: {}（支持 amd64 / i686）", arch);
    };
    let multilib = if arch == "i686" {
        "apt-get install -y -qq gcc-multilib g++-multilib\n"
    } else {
        ""
    };
    let urls = [
        format!("https://mirrors.ustc.edu.cn/gnu/libc/glibc-{}.tar.gz", ver),
        format!(
            "https://mirror.tuna.tsinghua.edu.cn/gnu/libc/glibc-{}.tar.gz",
            ver
        ),
        format!("https://ftp.gnu.org/gnu/libc/glibc-{}.tar.gz", ver),
    ];
    let url_list = urls
        .iter()
        .map(|u| format!("\"{}\"", u))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(format!(
        "set -e\napt-get update -qq\napt-get install -y -qq build-essential gawk bison python3 wget ca-certificates\n{multilib}ok=0\nfor u in {url_list}; do\n  if wget -q --timeout=60 -O /tmp/src.tar.gz \"$u\" && [ -s /tmp/src.tar.gz ]; then ok=1; break; fi\ndone\n[ \"$ok\" = 1 ]\nmkdir -p /tmp/src /tmp/build\ncd /tmp/src && tar xf /tmp/src.tar.gz --strip-components=1\ncd /tmp/build\n../src/configure --prefix=/out --disable-werror --enable-debug=yes {host_args}\nmake -j$(nproc)\nmake install\n"
    ))
}

pub fn build(
    cfg: &Config,
    ui: &Ui,
    version: &str,
    arch: &str,
    image: Option<&str>,
    prefix: Option<&str>,
    no_docker: bool,
) -> Result<String> {
    require_network(cfg.offline, "下载 glibc 源码")?;
    let ver = validate_version(version)?;
    let out_prefix = match prefix {
        Some(p) => std::path::PathBuf::from(p),
        None => cfg.data_dir.join("build").join(&ver).join(arch),
    };
    fs::create_dir_all(&out_prefix)
        .with_context(|| format!("创建构建目录失败: {}", out_prefix.display()))?;

    let docker_available = Command::new("docker")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let use_docker = !no_docker && docker_available;
    if !no_docker && !docker_available {
        ui.warn("未检测到 Docker，回退到宿主机编译");
    }

    if use_docker {
        let image = image.unwrap_or_else(|| toolchain_image(&ver));
        let script = build_script(&ver, arch)?;
        let tmp = tempfile::NamedTempFile::new()?;
        let (file, path) = tmp.keep()?;
        {
            use std::io::Write;
            let mut f = file;
            f.write_all(b"#!/bin/bash\n")?;
            f.write_all(script.as_bytes())?;
            f.flush()?;
        }
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        ui.info(&format!("使用 Docker 镜像 {} 编译 glibc {}", image, ver));
        let run_docker = |host_network: bool| -> Result<std::process::ExitStatus> {
            let mut cmd = Command::new("docker");
            cmd.arg("run").arg("--rm");
            if host_network {
                cmd.arg("--network=host");
            }
            cmd.arg("-v")
                .arg(format!("{}:/out", out_prefix.display()))
                .arg("-v")
                .arg(format!("{}:/build.sh:ro", path.display()))
                .arg(image)
                .arg("/build.sh");
            cmd.status().context("启动 docker 失败")
        };
        let mut status = run_docker(false)?;
        if !status.success() {
            ui.warn("Docker 默认网络启动失败，尝试 --network=host 重试");
            status = run_docker(true)?;
        }
        let _ = fs::remove_file(&path);
        if !status.success() {
            bail!("Docker 编译失败，退出码: {:?}", status.code());
        }
    } else {
        let srcs = cfg.data_dir.join("srcs");
        fs::create_dir_all(&srcs)?;
        let src_dir = srcs.join(format!("glibc-{}", ver));
        if !src_dir.is_dir() {
            let tarball = srcs.join(format!("glibc-{}.tar.gz", ver));
            if !tarball.is_file() {
                ui.info(&format!("下载源码: {}", source_url(&ver)));
                let client = crate::glibc_aio::http(cfg)?;
                client.download_to(&source_url(&ver), &tarball)?;
            }
            fs::create_dir_all(&src_dir)?;
            let file = fs::File::open(&tarball)?;
            let decoder = GzDecoder::new(file);
            let mut archive = tar::Archive::new(decoder);
            for entry in archive.entries()? {
                let mut entry = entry?;
                let path = entry.path()?.into_owned();
                let mut comps = path.components();
                let _ = comps.next(); // strip top-level directory
                let stripped: std::path::PathBuf = comps.as_path().to_path_buf();
                if stripped.as_os_str().is_empty() {
                    continue;
                }
                let dest = src_dir.join(stripped);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                if entry.header().entry_type().is_dir() {
                    fs::create_dir_all(&dest)?;
                } else if entry.header().entry_type().is_file() {
                    let mut out = fs::File::create(&dest)?;
                    std::io::copy(&mut entry, &mut out)?;
                } else if entry.header().entry_type().is_symlink() {
                    if let Some(link) = entry.link_name()? {
                        let _ = std::os::unix::fs::symlink(link, &dest);
                    }
                }
            }
        }
        let build_dir = src_dir.join("build");
        fs::create_dir_all(&build_dir)?;
        let mut configure = Command::new(src_dir.join("configure"));
        configure
            .arg(format!("--prefix={}", out_prefix.display()))
            .arg("--disable-werror")
            .arg("--enable-debug=yes")
            .current_dir(&build_dir);
        if arch == "i686" {
            configure.args([
                "--host=i686-linux-gnu",
                "--build=i686-linux-gnu",
                "CC=gcc -m32",
                "CXX=g++ -m32",
            ]);
        } else if arch != "amd64" {
            bail!("不支持的构建架构: {}", arch);
        }
        ui.info(&format!("配置 glibc {}", ver));
        let status = configure.status().context("运行 configure 失败")?;
        if !status.success() {
            bail!("configure 失败");
        }
        let jobs = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        ui.info("编译 glibc（可能需要几分钟）");
        let status = Command::new("make")
            .arg(format!("-j{}", jobs))
            .current_dir(&build_dir)
            .status()?;
        if !status.success() {
            bail!("make 失败");
        }
        let status = Command::new("make")
            .arg("install")
            .current_dir(&build_dir)
            .status()?;
        if !status.success() {
            bail!("make install 失败");
        }
    }
    Ok(out_prefix.display().to_string())
}
