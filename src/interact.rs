use anyhow::{bail, Context, Result};
use dialoguer::theme::ColorfulTheme;
use dialoguer::{Confirm, FuzzySelect, Input, Select};
use std::io::IsTerminal;
use std::path::PathBuf;

pub fn can_prompt() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn theme() -> ColorfulTheme {
    ColorfulTheme::default()
}

pub fn select(prompt: &str, items: &[String]) -> Result<usize> {
    if !can_prompt() {
        bail!("当前不是交互式终端，无法显示选择菜单");
    }
    if items.is_empty() {
        bail!("没有可选项");
    }
    let selection = Select::with_theme(&theme())
        .with_prompt(prompt)
        .items(items)
        .default(0)
        .max_length(18)
        .interact_opt()
        .context("交互式选择失败")?;
    selection.ok_or_else(|| anyhow::anyhow!("已取消"))
}

pub fn fuzzy_select(prompt: &str, items: &[String]) -> Result<usize> {
    if !can_prompt() {
        bail!("当前不是交互式终端，无法显示选择菜单");
    }
    if items.is_empty() {
        bail!("没有可选项");
    }
    let selection = FuzzySelect::with_theme(&theme())
        .with_prompt(prompt)
        .items(items)
        .default(0)
        .max_length(18)
        .interact_opt()
        .context("交互式选择失败")?;
    selection.ok_or_else(|| anyhow::anyhow!("已取消"))
}

pub fn input(prompt: &str, default: &str) -> Result<String> {
    if !can_prompt() {
        bail!("当前不是交互式终端，无法读取输入");
    }
    let value = Input::<String>::with_theme(&theme())
        .with_prompt(prompt)
        .allow_empty(true)
        .with_initial_text(default)
        .interact_text()
        .context("读取输入失败")?;
    if value.trim().is_empty() {
        Ok(default.to_string())
    } else {
        Ok(value.trim().to_string())
    }
}

pub fn input_required(prompt: &str, default: &str) -> Result<String> {
    loop {
        let value = input(prompt, default)?;
        if !value.trim().is_empty() {
            return Ok(value);
        }
        eprintln!("[!] 输入不能为空，请重新输入");
    }
}

pub fn input_optional(prompt: &str, default: &str) -> Result<Option<String>> {
    if !can_prompt() {
        return Ok(None);
    }
    let value = Input::<String>::with_theme(&theme())
        .with_prompt(prompt)
        .allow_empty(true)
        .with_initial_text(default)
        .interact_text()
        .context("读取输入失败")?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

pub fn confirm(prompt: &str, default: bool) -> Result<bool> {
    if !can_prompt() {
        return Ok(default);
    }
    Confirm::with_theme(&theme())
        .with_prompt(prompt)
        .default(default)
        .interact()
        .context("读取确认失败")
}

pub fn prompt_binary(prompt: &str, default: &str) -> Result<PathBuf> {
    let value = input_required(prompt, default)?;
    Ok(PathBuf::from(value))
}

/// 模糊匹配：优先精确、其次子串、最后字符子序列；保持可预测的排序。
pub fn fuzzy_matches(items: &[String], query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.to_vec();
    }
    let exact: Vec<String> = items
        .iter()
        .filter(|item| item.to_lowercase() == q)
        .cloned()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let substring: Vec<String> = items
        .iter()
        .filter(|item| item.to_lowercase().contains(&q))
        .cloned()
        .collect();
    if !substring.is_empty() {
        return substring;
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(i32, String)> = items
        .iter()
        .filter_map(|item| {
            let lower = item.to_lowercase();
            let mut score = 0i32;
            for token in &tokens {
                let s = subsequence_score(&lower, token)?;
                score += s;
            }
            Some((score, item.clone()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, item)| item).collect()
}

fn subsequence_score(haystack: &str, needle: &str) -> Option<i32> {
    let hay: Vec<char> = haystack.chars().collect();
    let mut pos = 0usize;
    let mut last = 0usize;
    let mut score = 100i32;
    for ch in needle.chars() {
        let idx = hay[pos..].iter().position(|c| *c == ch)? + pos;
        score -= (idx - last) as i32;
        last = idx;
        pos = idx + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vecs(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn fuzzy_substring_and_fallback() {
        let items = vecs(&[
            "2.35-0ubuntu3.19_amd64",
            "2.35-0ubuntu3.19_i386",
            "2.39-0ubuntu8.13_amd64",
        ]);
        assert_eq!(fuzzy_matches(&items, "2.39").len(), 1);
        assert_eq!(fuzzy_matches(&items, "235").len(), 2);
        assert_eq!(fuzzy_matches(&items, "2.35 amd").len(), 1);
        assert!(fuzzy_matches(&items, "zzz").is_empty());
    }
}
