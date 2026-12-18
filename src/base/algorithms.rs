use crate::base::enums::DownloadResource;
use crate::base::structs::{DownloadMeta, ResolvedResource};
use crate::error::Result;
use crate::template::{TemplateContext, TemplateRenderer};
// use crate::hash::{HashSource, HashFormat};

use chrono::Utc;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

// 函数一：计算当前下载速度
pub fn rate(downloaded: u64, elapsed: Duration) -> f64 {
    let elapsed = elapsed.as_secs_f64();
    if elapsed <= 0.0 {
        return 0.0;
    }
    let value = downloaded as f64 / elapsed;
    if value.is_finite() { value } else { 0.0 }
}

// 函数二：计算剩余时间
pub fn remaining_time(downloaded: u64, total: u64, elapsed: Duration) -> Duration {
    // 确保 downloaded 不大于 total
    if downloaded >= total {
        return Duration::ZERO;
    }

    let rate = rate(downloaded, elapsed);
    // 确保速率大于 0
    if !rate.is_finite() || rate <= 0.0 {
        return Duration::ZERO;
    }

    let remaining_secs = (total - downloaded) as f64 / rate;
    if !remaining_secs.is_finite() || remaining_secs <= 0.0 {
        return Duration::ZERO;
    }
    // `Duration::from_secs_f64` panics on overflow. Clamp absurd ETAs (10,000 years)
    // so untrusted progress values can never take down a reporter.
    const MAX_REMAINING_SECS: f64 = 315_576_000_000.0;
    Duration::from_secs_f64(remaining_secs.min(MAX_REMAINING_SECS))
}

// 函数三：计算下载进度
pub fn progress(downloaded: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    (downloaded as f64 / total as f64).clamp(0.0, 1.0)
}

// 函数四：计算下载速度、剩余时间、下载进度
pub fn rate_remaining_progress(
    downloaded: u64,
    total: u64,
    elapsed: Duration,
) -> (f64, Duration, f64) {
    let rate = rate(downloaded, elapsed);
    let remaining_time = remaining_time(downloaded, total, elapsed);
    let progress = progress(downloaded, total);
    (rate, remaining_time, progress)
}

fn content_disposition_regex() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?xi)
            (?:filename\*\s*=\s*(?P<charset>[^']*)'[^']*'(?P<enc_filename>[^;]+)) |
            (?:filename\s*=\s*"(?P<quoted_filename>(?:\\"|[^"])*)") |
            (?:filename\s*=\s*(?P<plain_filename>[^;"][^;]*))
            "#,
        )
        .expect("the built-in Content-Disposition regex is valid")
    })
}

/// 解析Content-Disposition头获取文件名（支持RFC 5987编码）
pub fn parse_content_disposition(header_value: &str) -> Option<String> {
    let captures = content_disposition_regex().captures(header_value)?;

    // 优先处理RFC 5987编码的文件名
    if let (Some(charset), Some(enc_filename)) =
        (captures.name("charset"), captures.name("enc_filename"))
    {
        return decode_encoded_filename(enc_filename.as_str().trim(), charset.as_str().trim());
    }

    // 处理带引号的文件名
    if let Some(quoted) = captures.name("quoted_filename") {
        return Some(quoted.as_str().replace("\\\"", "\""));
    }

    // 处理普通文件名
    captures
        .name("plain_filename")
        .map(|m| m.as_str().trim().to_string())
}

/// 解码RFC 5987编码的文件名
fn decode_encoded_filename(filename: &str, charset: &str) -> Option<String> {
    let bytes: Vec<u8> = percent_encoding::percent_decode_str(filename).collect();

    if charset.eq_ignore_ascii_case("utf-8") || charset.eq_ignore_ascii_case("us-ascii") {
        String::from_utf8(bytes).ok()
    } else if charset.eq_ignore_ascii_case("iso-8859-1") {
        // encoding_rs intentionally exposes the WHATWG mapping for ISO-8859-1,
        // which is windows-1252.
        Some(encoding_rs::WINDOWS_1252.decode(&bytes).0.into_owned())
    } else {
        None
    }
}

pub async fn organize_by_type(meta: &DownloadMeta) -> Result<PathBuf> {
    let mime_type = meta
        .content_type
        .as_deref()
        .unwrap_or("application/octet-stream");
    let top_level = mime_type
        .split(['/', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let categories = match top_level.as_str() {
        "image" => "media/images",
        "video" => "media/videos",
        "audio" => "media/audio",
        "text" => "documents",
        "application" => "binaries",
        _ => "others",
    };
    Ok(PathBuf::from(categories))
}

pub async fn organize_by_domain(resolved: &ResolvedResource) -> Result<PathBuf> {
    let host = reqwest::Url::parse(&resolved.url)
        .map_err(|_| "Invalid URL")?
        .host_str()
        .map(str::to_string)
        .unwrap_or_default();
    let domain = sanitize_filename(&host);
    let domain = if domain.is_empty() {
        "unknown".to_string()
    } else {
        domain
    };
    Ok(PathBuf::from(domain))
}

pub async fn auto_filename(resolved: &ResolvedResource, meta: &DownloadMeta) -> Result<String> {
    // 优先使用从实际响应头解析出的文件名。
    if let Some(filename) = meta.suggested_filename.as_deref() {
        let sanitized = sanitize_filename(filename);
        if !sanitized.is_empty() {
            return Ok(sanitized);
        }
    }

    // 其次使用解析器额外提供的 Content-Disposition 头。
    if let Some(disposition) = resolved
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-disposition"))
        .map(|(_, v)| v)
    {
        if let Some(filename) = parse_content_disposition(disposition) {
            let sanitized = sanitize_filename(&filename);
            if !sanitized.is_empty() {
                return Ok(sanitized);
            }
        }
    }

    // 从 URL 路径获取文件名
    if let Some(url_filename) = reqwest::Url::parse(&resolved.url).ok().and_then(|u| {
        u.path_segments()
            .and_then(|mut s| s.next_back().map(str::to_string))
    }) {
        let decoded = clearify_filename(&url_filename);
        let sanitized = sanitize_filename(&decoded);
        if !sanitized.is_empty() {
            return Ok(sanitized);
        }
    }

    generate_random_filename(meta)
}

fn generate_random_filename(meta: &DownloadMeta) -> Result<String> {
    let ext = meta
        .suggested_filename
        .as_ref()
        .and_then(|s| PathBuf::from(s).extension().map(|e| e.to_os_string()))
        .and_then(|e| e.to_str().map(sanitize_filename))
        .filter(|s| !s.is_empty())
        .unwrap_or("bin".to_string());
    let random_name = uuid::Uuid::new_v4().to_string();
    Ok(format!("{}.{}", random_name, ext))
}

// 把%20等转义字符替换成对应的字符
fn clearify_filename(name: &str) -> String {
    percent_encoding::percent_decode_str(name)
        .decode_utf8_lossy()
        .to_string()
}

/// Turn an untrusted filename (from a URL or response header) into a single,
/// safe path component. Path separators are dropped by keeping only the last
/// component; characters that are invalid on Windows are replaced.
fn sanitize_filename(name: &str) -> String {
    let last_component = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut sanitized = String::with_capacity(last_component.len());
    for c in last_component.chars() {
        if c.is_control() {
            continue;
        }
        if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            sanitized.push('_');
        } else {
            sanitized.push(c);
        }
    }
    let trimmed = sanitized.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// Truncate to `max_length` characters while preserving a short extension.
///
/// Counting characters (not bytes) and taking from an iterator keeps the
/// result on a UTF-8 boundary, and the checked arithmetic removes the
/// underflow/out-of-bounds panics of the previous byte-slicing implementation.
fn truncate_filename(name: &str, max_length: usize) -> String {
    if name.chars().count() <= max_length {
        return name.to_string();
    }
    if max_length == 0 {
        return String::new();
    }

    let (stem, suffix) = match name.rfind('.') {
        Some(idx) if idx > 0 => {
            let ext = &name[idx..];
            if ext.chars().count() < max_length {
                (&name[..idx], ext)
            } else {
                (name, "")
            }
        }
        _ => (name, ""),
    };

    let keep = max_length - suffix.chars().count();
    let mut truncated: String = stem.chars().take(keep).collect();
    truncated.push_str(suffix);
    if suffix.is_empty() {
        truncated = truncated.trim_end_matches(['.', ' ']).to_string();
    }
    truncated
}

pub async fn custom_filename(
    resource: &DownloadResource,
    resolved: &ResolvedResource,
    renderer: &TemplateRenderer,
    meta: &DownloadMeta,
    template: &str,
    max_length: usize,
) -> Result<String> {
    // 创建模板渲染上下文
    let parsed_url = reqwest::Url::parse(&resolved.url).ok();

    let domain = parsed_url
        .as_ref()
        .and_then(|u| u.host_str().map(|s| s.to_string()));
    let context = TemplateContext {
        url: &resolved.url,
        domain: domain.as_deref(),
        filename: meta.suggested_filename.as_deref().unwrap_or("file"),
        extension: meta
            .suggested_filename
            .as_ref()
            .and_then(|f| Path::new(f).extension())
            .and_then(|e| e.to_str()),
        meta,
        download_time: Utc::now(),
        custom_data: Some({
            let mut map = HashMap::new();
            // 添加资源特定数据
            if let DownloadResource::Id(id) = resource {
                map.insert("resource_id".into(), id.clone());
            }
            map
        }),
    };

    // println!("Template: {}", template);
    // println!("Context: {:?}", context);
    // 渲染模板
    let raw_name = renderer.render_path_template(template, &context)?;

    // println!("Raw name: {}", raw_name);

    // 先解码再清理：否则 %2F 等转义会在清理之后重新变成路径分隔符。
    let clarified = clearify_filename(&raw_name);
    let sanitized = sanitize_filename(&clarified);
    let final_name = truncate_filename(&sanitized, max_length);
    if final_name.is_empty() {
        return Err("Template produced an empty filename".into());
    }

    Ok(final_name)
}

/// 生成自定义目录结构
pub async fn custom_directory(
    template: &str,
    context: &TemplateContext<'_>,
    renderer: &TemplateRenderer,
) -> Result<PathBuf> {
    let dir_path = renderer.render_path_template(template, context)?;

    // 清理路径中的非法字符
    let sanitized_path = sanitize_path(&dir_path)?;

    // 分解路径组件并验证
    let components: Vec<&str> = sanitized_path.split('/').collect();
    if components.iter().filter(|c| !c.is_empty()).count() > 10 {
        return Err("Path too deep".into());
    }

    Ok(PathBuf::from(sanitized_path))
}

/// 路径清理和验证
fn sanitize_path(path: &str) -> Result<String> {
    let mut sanitized = path.replace('\\', "/"); // 统一分隔符

    // 移除危险字符
    let forbidden = ['<', '>', ':', '"', '|', '?', '*'];
    for c in &forbidden {
        sanitized = sanitized.replace(*c, "");
    }

    // 只保留普通的相对路径组件，拒绝任何父目录跳转。
    let mut parts = Vec::new();
    for part in sanitized.split('/') {
        let part = part.trim();
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".."
            || Path::new(part)
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err("Invalid path: parent directory traversal is not allowed".into());
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

// 根据输入的字符串，生成8~14位数u32，不用哈希
pub fn generate_task_id(input: &str) -> u32 {
    let mut id: u64 = 0;
    for (i, c) in input.chars().enumerate() {
        let weight = (i as u64).wrapping_add(1);
        id = id.wrapping_add((c as u64).wrapping_mul(weight));
    }
    (id % 1_000_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_is_finite_for_zero_elapsed() {
        assert_eq!(rate(100, Duration::ZERO), 0.0);
        assert_eq!(rate(0, Duration::from_secs(1)), 0.0);
        assert_eq!(rate(100, Duration::from_secs(2)), 50.0);
    }

    #[test]
    fn remaining_time_handles_unknown_and_complete_totals() {
        assert_eq!(remaining_time(0, 0, Duration::from_secs(1)), Duration::ZERO);
        assert_eq!(
            remaining_time(10, 10, Duration::from_secs(1)),
            Duration::ZERO
        );
        assert_eq!(
            remaining_time(11, 10, Duration::from_secs(1)),
            Duration::ZERO
        );
        assert_eq!(remaining_time(10, 100, Duration::ZERO), Duration::ZERO);
        assert_eq!(
            remaining_time(50, 100, Duration::from_secs(1)),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn progress_is_bounded_and_defined_for_zero_total() {
        assert_eq!(progress(0, 0), 0.0);
        assert_eq!(progress(10, 0), 0.0);
        assert_eq!(progress(0, 10), 0.0);
        assert_eq!(progress(5, 10), 0.5);
        assert_eq!(progress(20, 10), 1.0);
        let (rate, remaining, progress) = rate_remaining_progress(0, 0, Duration::from_secs(1));
        assert!(rate.is_finite() && remaining == Duration::ZERO && progress == 0.0);
    }

    #[test]
    fn parses_quoted_plain_and_extended_disposition_filenames() {
        assert_eq!(
            parse_content_disposition(r#"attachment; filename="report.txt""#),
            Some("report.txt".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename=report.txt; size=12"),
            Some("report.txt".to_string())
        );
        assert_eq!(
            parse_content_disposition(r#"attachment; filename="a\"b.txt""#),
            Some("a\"b.txt".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename*=UTF-8''%E4%B8%AD%E6%96%87.txt"),
            Some("中文.txt".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; FILENAME*=utf-8''%E2%9C%93.txt"),
            Some("✓.txt".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename*=ISO-8859-1''caf%E9.txt"),
            Some("café.txt".to_string())
        );
        assert_eq!(parse_content_disposition("attachment"), None);
        assert_eq!(parse_content_disposition("filename=\"unterminated"), None);
    }

    #[test]
    fn percent_encoded_filename_replaces_only_the_last_component() {
        assert_eq!(sanitize_filename("../evil.txt"), "evil.txt");
        assert_eq!(sanitize_filename("..\\evil.txt"), "evil.txt");
        assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
        assert_eq!(custom_decode_and_sanitize("..%2F..%2Fevil.txt"), "evil.txt");
        assert_eq!(sanitize_filename("  ..  "), "");
        assert_eq!(sanitize_filename("bad:name?.txt"), "bad_name_.txt");
    }

    fn custom_decode_and_sanitize(name: &str) -> String {
        sanitize_filename(&clearify_filename(name))
    }

    #[test]
    fn truncate_respects_character_limits_and_keeps_extension() {
        assert_eq!(truncate_filename("short.txt", 20), "short.txt");
        assert_eq!(truncate_filename("", 0), "");
        assert_eq!(truncate_filename("anything", 0), "");
        assert_eq!(truncate_filename("abcdef.txt", 8), "abcd.txt");
        assert_eq!(truncate_filename("abcdef.verylongext", 5), "abcde");
        assert_eq!(truncate_filename("中文名字很长.txt", 8), "中文名字.txt");
        assert_eq!(truncate_filename("日本語のファイル.txt", 6), "日本.txt");
        assert_eq!(truncate_filename("abcdef", 3), "abc");
    }

    #[test]
    fn sanitize_path_rejects_parent_traversal() {
        assert_eq!(sanitize_path("a/b/c").unwrap(), "a/b/c");
        assert_eq!(sanitize_path("a//b/./c").unwrap(), "a/b/c");
        assert!(
            sanitize_path("../escape")
                .unwrap_err()
                .to_string()
                .contains("traversal")
        );
        assert!(sanitize_path("a/../../b").is_err());
        assert_eq!(
            sanitize_path("C:\\Windows").unwrap_or_default(),
            "C/Windows"
        );
    }

    #[test]
    fn task_id_never_overflows_on_long_input() {
        let long = "x".repeat(100_000);
        assert!(generate_task_id(&long) < 1_000_000);
        assert_eq!(generate_task_id("abc"), 590);
    }
}
