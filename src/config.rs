use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_UPDATE_REPO: &str = "SceAce/Pwninit";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glibc_root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_missing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_probe: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe_timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_repo: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub config_path: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub glibc_root: Option<PathBuf>,
    pub proxy: Option<String>,
    pub mirror: Option<String>,
    pub offline: bool,
    pub auto_missing: bool,
    pub exec_probe: bool,
    pub probe_timeout: u64,
    pub update_repo: String,
    pub interactive: bool,
    pub raw: ConfigFile,
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn default_config_path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    base.join("pwninit").join("config.toml")
}

pub fn default_data_dir() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
        .join("pwninit")
}

pub fn default_cache_dir() -> PathBuf {
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"))
        .join("pwninit")
}

impl Config {
    pub fn load(
        config_path_override: Option<&Path>,
        data_dir_override: Option<&Path>,
        glibc_root_override: Option<&Path>,
    ) -> Result<Self> {
        let config_path = config_path_override
            .map(PathBuf::from)
            .unwrap_or_else(default_config_path);
        let raw: ConfigFile = if config_path.exists() {
            let text = fs::read_to_string(&config_path)
                .with_context(|| format!("读取配置文件失败: {}", config_path.display()))?;
            toml::from_str(&text)
                .with_context(|| format!("解析配置文件失败: {}", config_path.display()))?
        } else {
            ConfigFile::default()
        };

        let data_dir = data_dir_override
            .map(PathBuf::from)
            .or_else(|| env::var_os("PWNINIT_DATA_DIR").map(PathBuf::from))
            .unwrap_or_else(default_data_dir);
        let cache_dir = env::var_os("PWNINIT_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(default_cache_dir);

        let glibc_root = glibc_root_override
            .map(PathBuf::from)
            .or_else(|| env::var_os("GLIBC_AIO_DIR").map(PathBuf::from))
            .or_else(|| env::var_os("PWNINIT_GLIBC_ROOT").map(PathBuf::from))
            .or_else(|| raw.glibc_root.as_ref().map(PathBuf::from));

        let proxy = env::var("PWNINIT_PROXY")
            .ok()
            .or_else(|| env::var("HTTPS_PROXY").ok())
            .or_else(|| env::var("https_proxy").ok())
            .or_else(|| env::var("HTTP_PROXY").ok())
            .or_else(|| env::var("http_proxy").ok())
            .or_else(|| raw.proxy.clone());

        let offline = env::var("PWNINIT_OFFLINE")
            .ok()
            .map(|v| truthy(&v))
            .or(raw.offline)
            .unwrap_or(false);
        let auto_missing = raw.auto_missing.unwrap_or(false);
        let exec_probe = env::var("PWNINIT_EXEC_PROBE")
            .ok()
            .map(|v| truthy(&v))
            .or(raw.exec_probe)
            .unwrap_or(true);
        let probe_timeout = raw.probe_timeout.unwrap_or(2);
        let update_repo = env::var("PWNINIT_UPDATE_REPO")
            .ok()
            .or_else(|| raw.update_repo.clone())
            .unwrap_or_else(|| DEFAULT_UPDATE_REPO.to_string());

        Ok(Self {
            config_path,
            data_dir,
            cache_dir,
            glibc_root,
            proxy,
            mirror: raw.mirror.clone(),
            offline,
            auto_missing,
            exec_probe,
            probe_timeout,
            update_repo,
            interactive: false,
            raw,
        })
    }

    pub fn require_glibc_root(&self) -> Result<&Path> {
        let root = self.glibc_root.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "尚未配置 glibc-all-in-one 目录。请运行 install.sh，或设置 glibc_root / GLIBC_AIO_DIR。"
            )
        })?;
        if !root.is_dir() {
            anyhow::bail!("glibc-all-in-one 目录不存在: {}", root.display());
        }
        Ok(root)
    }

    pub fn libs_dir(&self) -> Result<PathBuf> {
        Ok(self.require_glibc_root()?.join("libs"))
    }

    pub fn debs_dir(&self) -> Result<PathBuf> {
        Ok(self.require_glibc_root()?.join("debs"))
    }

    pub fn list_file(&self) -> Result<PathBuf> {
        Ok(self.require_glibc_root()?.join("list"))
    }

    pub fn symdb_dir(&self) -> PathBuf {
        self.cache_dir.join("symdb")
    }

    pub fn hashdb_dir(&self) -> PathBuf {
        self.cache_dir.join("hashdb")
    }

    pub fn index_dir(&self) -> PathBuf {
        self.cache_dir.join("index")
    }

    pub fn set_value(&mut self, key: &str, value: &str) -> Result<()> {
        let bool_val = || truthy(value);
        match key {
            "glibc_root" | "glibc.root" => {
                self.raw.glibc_root = Some(value.to_string());
                self.glibc_root = Some(PathBuf::from(value));
            }
            "proxy" => {
                self.raw.proxy = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                self.proxy = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
            }
            "mirror" => {
                self.raw.mirror = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                self.mirror = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
            }
            "offline" => {
                let v = bool_val();
                self.raw.offline = Some(v);
                self.offline = v;
            }
            "auto_missing" => {
                let v = bool_val();
                self.raw.auto_missing = Some(v);
                self.auto_missing = v;
            }
            "exec_probe" => {
                let v = bool_val();
                self.raw.exec_probe = Some(v);
                self.exec_probe = v;
            }
            "probe_timeout" => {
                let n: u64 = value.parse().context("probe_timeout 需要整数秒")?;
                self.raw.probe_timeout = Some(n);
                self.probe_timeout = n;
            }
            "update_repo" => {
                self.raw.update_repo = Some(value.to_string());
                self.update_repo = value.to_string();
            }
            other => anyhow::bail!(
                "未知配置项: {}（支持: glibc_root, proxy, mirror, offline, auto_missing, exec_probe, probe_timeout, update_repo）",
                other
            ),
        }
        self.save()
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建配置目录失败: {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(&self.raw)?;
        fs::write(&self.config_path, text)
            .with_context(|| format!("写入配置文件失败: {}", self.config_path.display()))?;
        Ok(())
    }
}

pub fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values() {
        assert!(truthy("1"));
        assert!(truthy("TRUE"));
        assert!(truthy(" yes "));
        assert!(!truthy("0"));
        assert!(!truthy("off"));
    }
}
