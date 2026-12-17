use anyhow::{bail, Context, Result};
use goblin::elf::dynamic::{
    DF_1_NOW, DF_BIND_NOW, DT_BIND_NOW, DT_FLAGS, DT_FLAGS_1, DT_RPATH, DT_RUNPATH,
};
use goblin::elf::header::{EM_386, EM_AARCH64, EM_ARM, EM_X86_64, ET_DYN};
use goblin::elf::program_header::{PF_X, PT_GNU_RELRO, PT_GNU_STACK};
use goblin::elf::Elf;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckSec {
    pub relro: String,
    pub canary: bool,
    pub nx: bool,
    pub pie: bool,
    pub rpath: Option<String>,
    pub runpath: Option<String>,
}

impl CheckSec {
    pub fn display_lines(&self) -> Vec<String> {
        vec![
            format!("RELRO:    {}", self.relro),
            format!("Canary:   {}", yes_no(self.canary)),
            format!("NX:       {}", yes_no(self.nx)),
            format!("PIE:      {}", yes_no(self.pie)),
        ]
    }
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "enabled"
    } else {
        "disabled"
    }
}

pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("读取文件失败: {}", path.display()))
}

pub fn ensure_elf(path: &Path) -> Result<()> {
    if !path.is_file() {
        bail!("文件不存在: {}", path.display());
    }
    let bytes = read_bytes(path)?;
    if bytes.len() < 4 || &bytes[0..4] != b"\x7fELF" {
        bail!("不是 ELF 文件: {}", path.display());
    }
    Ok(())
}

pub fn is_elf(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => bytes.len() >= 4 && &bytes[0..4] == b"\x7fELF",
        Err(_) => false,
    }
}

pub struct ParsedElf {
    pub bytes: Vec<u8>,
}

impl ParsedElf {
    pub fn load(path: &Path) -> Result<Self> {
        Ok(Self {
            bytes: read_bytes(path)?,
        })
    }

    pub fn elf(&self) -> Result<Elf<'_>> {
        Elf::parse(&self.bytes).with_context(|| "解析 ELF 失败".to_string())
    }
}

pub fn arch_of(path: &Path) -> Result<String> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    let arch = match elf.header.e_machine {
        EM_X86_64 => "amd64",
        EM_386 => "i386",
        EM_AARCH64 => "aarch64",
        EM_ARM => "arm",
        other => bail!("不支持的 ELF 架构: machine={}", other),
    };
    Ok(arch.to_string())
}

pub fn deb_arch(arch: &str) -> &str {
    match arch {
        "aarch64" => "arm64",
        "arm" => "armhf",
        other => other,
    }
}

pub fn default_ld_name(arch: &str) -> &'static str {
    match arch {
        "amd64" => "ld-linux-x86-64.so.2",
        "i386" => "ld-linux.so.2",
        "aarch64" => "ld-linux-aarch64.so.1",
        "arm" => "ld-linux-armhf.so.3",
        _ => "ld-linux-x86-64.so.2",
    }
}

pub fn interpreter(path: &Path) -> Result<Option<String>> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    Ok(elf.interpreter.map(|s| s.to_string()))
}

pub fn needed_libs(path: &Path) -> Result<Vec<String>> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    Ok(elf.libraries.iter().map(|s| s.to_string()).collect())
}

pub fn rpaths(path: &Path) -> Result<(Option<String>, Option<String>)> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    let mut rpath = None;
    let mut runpath = None;
    if let Some(dynamic) = &elf.dynamic {
        for dyn_entry in &dynamic.dyns {
            if dyn_entry.d_tag == DT_RPATH {
                rpath = elf
                    .dynstrtab
                    .get_at(dyn_entry.d_val as usize)
                    .map(|s| s.to_string());
            } else if dyn_entry.d_tag == DT_RUNPATH {
                runpath = elf
                    .dynstrtab
                    .get_at(dyn_entry.d_val as usize)
                    .map(|s| s.to_string());
            }
        }
    }
    Ok((rpath, runpath))
}

pub fn checksec(path: &Path) -> Result<CheckSec> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;

    let pie = elf.header.e_type == ET_DYN;
    let has_relro = elf.program_headers.iter().any(|p| p.p_type == PT_GNU_RELRO);
    let nx = elf
        .program_headers
        .iter()
        .find(|p| p.p_type == PT_GNU_STACK)
        .map(|p| (p.p_flags & PF_X) == 0)
        .unwrap_or(false);

    let mut bind_now = false;
    let mut rpath = None;
    let mut runpath = None;
    if let Some(dynamic) = &elf.dynamic {
        for dyn_entry in &dynamic.dyns {
            match dyn_entry.d_tag {
                DT_BIND_NOW => bind_now = true,
                DT_FLAGS if dyn_entry.d_val & DF_BIND_NOW != 0 => bind_now = true,
                DT_FLAGS_1 if dyn_entry.d_val & DF_1_NOW != 0 => bind_now = true,
                DT_RPATH => {
                    rpath = elf
                        .dynstrtab
                        .get_at(dyn_entry.d_val as usize)
                        .map(|s| s.to_string())
                }
                DT_RUNPATH => {
                    runpath = elf
                        .dynstrtab
                        .get_at(dyn_entry.d_val as usize)
                        .map(|s| s.to_string())
                }
                _ => {}
            }
        }
    }

    let mut canary = false;
    for sym in elf.dynsyms.iter() {
        if let Some(name) = elf.dynstrtab.get_at(sym.st_name) {
            if name == "__stack_chk_fail" {
                canary = true;
                break;
            }
        }
    }
    if !canary {
        for sym in elf.syms.iter() {
            if let Some(name) = elf.strtab.get_at(sym.st_name) {
                if name == "__stack_chk_fail" {
                    canary = true;
                    break;
                }
            }
        }
    }

    let relro = if has_relro && bind_now {
        "Full RELRO"
    } else if has_relro {
        "Partial RELRO"
    } else {
        "No RELRO"
    };

    Ok(CheckSec {
        relro: relro.to_string(),
        canary,
        nx,
        pie,
        rpath,
        runpath,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolInfo {
    pub name: String,
    pub addr: u64,
    pub size: u64,
    #[serde(rename = "type")]
    pub sym_type: String,
    pub bind: String,
}

fn type_name(t: u8) -> &'static str {
    match t {
        0 => "NOTYPE",
        1 => "OBJECT",
        2 => "FUNC",
        3 => "SECTION",
        4 => "FILE",
        5 => "COMMON",
        6 => "TLS",
        10 => "IFUNC",
        _ => "OTHER",
    }
}

fn bind_name(b: u8) -> &'static str {
    match b {
        0 => "LOCAL",
        1 => "GLOBAL",
        2 => "WEAK",
        10 => "UNIQUE",
        _ => "OTHER",
    }
}

pub fn symbols(path: &Path) -> Result<Vec<SymbolInfo>> {
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    let mut out = Vec::new();
    for sym in elf.dynsyms.iter() {
        if sym.st_value == 0 {
            continue;
        }
        let Some(name) = elf.dynstrtab.get_at(sym.st_name) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let t = sym.st_info & 0x0f;
        let b = sym.st_info >> 4;
        out.push(SymbolInfo {
            name: name.to_string(),
            addr: sym.st_value,
            size: sym.st_size,
            sym_type: type_name(t).to_string(),
            bind: bind_name(b).to_string(),
        });
    }
    if out.is_empty() {
        for sym in elf.syms.iter() {
            if sym.st_value == 0 {
                continue;
            }
            let Some(name) = elf.strtab.get_at(sym.st_name) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let t = sym.st_info & 0x0f;
            let b = sym.st_info >> 4;
            out.push(SymbolInfo {
                name: name.to_string(),
                addr: sym.st_value,
                size: sym.st_size,
                sym_type: type_name(t).to_string(),
                bind: bind_name(b).to_string(),
            });
        }
    }
    out.sort_by(|a, b| a.addr.cmp(&b.addr).then(a.name.cmp(&b.name)));
    Ok(out)
}

pub fn symbols_map(path: &Path) -> Result<std::collections::BTreeMap<String, u64>> {
    let mut map = std::collections::BTreeMap::new();
    for sym in symbols(path)? {
        map.entry(sym.name).or_insert(sym.addr);
    }
    Ok(map)
}

pub fn build_id(path: &Path) -> Result<Option<String>> {
    let bytes = read_bytes(path)?;
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    for section in &elf.section_headers {
        let name = elf.shdr_strtab.get_at(section.sh_name).unwrap_or("");
        if name != ".note.gnu.build-id" {
            continue;
        }
        let start = section.sh_offset as usize;
        let end = start.saturating_add(section.sh_size as usize);
        if end > bytes.len() {
            continue;
        }
        let mut pos = start;
        while pos + 12 <= end {
            let namesz = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let descsz = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
            let ntype = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap());
            let name_start = pos + 12;
            let name_end = name_start.saturating_add(namesz);
            let desc_start = align4(name_end);
            let desc_end = desc_start.saturating_add(descsz);
            if desc_end > end {
                break;
            }
            if ntype == 3 && name_start <= end && name_end <= end {
                let desc = &bytes[desc_start..desc_end];
                return Ok(Some(hex(desc)));
            }
            pos = align4(desc_end);
        }
    }
    Ok(None)
}

fn align4(v: usize) -> usize {
    (v + 3) & !3
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn fingerprint(path: &Path) -> Result<Option<String>> {
    use sha2::{Digest, Sha256};
    let map = symbols_map(path)?;
    if map.is_empty() {
        return Ok(None);
    }
    let mut names: Vec<&String> = map.keys().collect();
    names.sort();
    let canonical = names
        .iter()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    Ok(Some(hex(&hasher.finalize())))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StringMatch {
    pub offset: u64,
    pub value: String,
}

pub fn search_strings(path: &Path, pattern: &str) -> Result<Vec<StringMatch>> {
    let re = regex::bytes::Regex::new(pattern)
        .with_context(|| format!("无效的正则表达式: {}", pattern))?;
    let parsed = ParsedElf::load(path)?;
    let elf = parsed.elf()?;
    let mut matches = Vec::new();
    for section in &elf.section_headers {
        let name = elf.shdr_strtab.get_at(section.sh_name).unwrap_or("");
        if name != ".rodata" && name != ".data" {
            continue;
        }
        let start = section.sh_offset as usize;
        let end = start.saturating_add(section.sh_size as usize);
        if end > parsed.bytes.len() {
            continue;
        }
        let data = &parsed.bytes[start..end];
        for m in re.find_iter(data) {
            matches.push(StringMatch {
                offset: (start + m.start()) as u64,
                value: String::from_utf8_lossy(m.as_bytes()).to_string(),
            });
        }
    }
    Ok(matches)
}
