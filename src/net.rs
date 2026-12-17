use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

#[derive(Clone)]
pub struct HttpClient {
    agent: ureq::Agent,
}

impl HttpClient {
    pub fn new(proxy: Option<&str>, timeout_secs: u64) -> Result<Self> {
        let mut builder = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent("pwninit/2.0");
        if let Some(proxy) = proxy.filter(|p| !p.trim().is_empty()) {
            let parsed =
                ureq::Proxy::new(proxy).with_context(|| format!("无效的代理地址: {}", proxy))?;
            builder = builder.proxy(parsed);
        }
        Ok(Self {
            agent: builder.build(),
        })
    }

    pub fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let resp = self
            .agent
            .get(url)
            .call()
            .with_context(|| format!("请求失败: {}", url))?;
        let mut reader = resp.into_reader();
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .with_context(|| format!("读取响应失败: {}", url))?;
        Ok(buf)
    }

    pub fn get_text(&self, url: &str) -> Result<String> {
        let bytes = self.get_bytes(url)?;
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    pub fn get_json(&self, url: &str) -> Result<serde_json::Value> {
        let bytes = self.get_bytes(url)?;
        serde_json::from_slice(&bytes).with_context(|| format!("解析 JSON 失败: {}", url))
    }

    pub fn post_json(&self, url: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
        let resp = self
            .agent
            .post(url)
            .set("Content-Type", "application/json")
            .send_json(body.clone())
            .with_context(|| format!("请求失败: {}", url))?;
        let mut reader = resp.into_reader();
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .with_context(|| format!("读取响应失败: {}", url))?;
        serde_json::from_slice(&buf).with_context(|| format!("解析 JSON 失败: {}", url))
    }

    pub fn download_to(&self, url: &str, target: &Path) -> Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建目录失败: {}", parent.display()))?;
        }
        let tmp = target.with_extension(format!(
            "{}.part",
            target
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("download")
        ));
        let bytes = self.get_bytes(url)?;
        if bytes.is_empty() {
            bail!("下载内容为空: {}", url);
        }
        let mut file = fs::File::create(&tmp)
            .with_context(|| format!("创建临时文件失败: {}", tmp.display()))?;
        file.write_all(&bytes)
            .with_context(|| format!("写入临时文件失败: {}", tmp.display()))?;
        file.flush()?;
        drop(file);
        fs::rename(&tmp, target)
            .with_context(|| format!("移动下载文件失败: {}", target.display()))?;
        Ok(())
    }
}

pub fn require_network(offline: bool, what: &str) -> Result<()> {
    if offline {
        return Err(anyhow!("离线模式已开启，无法{}", what));
    }
    Ok(())
}
