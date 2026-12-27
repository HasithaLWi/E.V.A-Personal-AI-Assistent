use crate::authority::{ActionProposal, ConfirmFn, PermissionLevel};
use crate::config::EvaConfig;
use crate::memory::BrainStore;
use crate::providers::{build_https_agent, redact_sensitive_text};
use crate::rag;
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct ScrapedPageReport {
    pub url: String,
    pub used_headless_edge: bool,
    pub markdown: String,
    pub links_found: usize,
    pub redactions: usize,
    pub saved_knowledge_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResearchHit {
    pub source: String,
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResearchReport {
    pub source: String,
    pub query: String,
    pub hits: Vec<ResearchHit>,
    pub saved_knowledge_path: Option<String>,
    pub consultation_id: Option<i64>,
}

fn build_http_agent() -> Result<ureq::Agent> {
    build_https_agent(8, 20)
}

/// Validates outbound documentation URLs: requires `https://` or `http://`,
/// and blocks localhost / loopback / link-local / private RFC1918 targets to prevent SSRF.
pub fn validate_public_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else {
        bail!("Only public http:// or https:// URLs are allowed.");
    };

    let host_port = rest.split('/').next().unwrap_or("");
    let host_port = host_port.split('?').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
            .to_lowercase()
    } else {
        host_port.split(':').next().unwrap_or("").to_lowercase()
    };

    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host == "::1"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || host == "0.0.0.0"
        || is_rfc1918_172(&host)
    {
        bail!("Blocked private or loopback host '{}' for safety.", host);
    }
    Ok(trimmed.to_string())
}

fn is_rfc1918_172(host: &str) -> bool {
    let mut parts = host.split('.');
    if let (Some("172"), Some(second)) = (parts.next(), parts.next()) {
        if let Ok(octet) = second.parse::<u8>() {
            return (16..=31).contains(&octet);
        }
    }
    false
}

/// Minimal percent-encoder for official REST API query strings.
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Strips HTML `<script>`, `<style>`, tags, and common entities into readable plain text.
pub fn strip_html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut in_tag = false;
    let mut skip_block: Option<&str> = None;

    while i < bytes.len() {
        if let Some(end_marker) = skip_block {
            let tail = &html[i..];
            if tail
                .get(..end_marker.len())
                .map_or(false, |s| s.eq_ignore_ascii_case(end_marker))
            {
                i += end_marker.len();
                skip_block = None;
                continue;
            }
            if let Some(ch) = tail.chars().next() {
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        let tail = &html[i..];
        if !in_tag {
            if tail
                .get(..7)
                .map_or(false, |s| s.eq_ignore_ascii_case("<script"))
            {
                skip_block = Some("</script>");
                i += 7;
                continue;
            }
            if tail
                .get(..6)
                .map_or(false, |s| s.eq_ignore_ascii_case("<style"))
            {
                skip_block = Some("</style>");
                i += 6;
                continue;
            }
        }

        let ch = tail.chars().next().unwrap();
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
        i += ch.len_utf8();
    }

    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for ch in s.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "note".to_string()
    } else {
        clean
    }
}

fn save_report_to_knowledge(
    cfg: &EvaConfig,
    store: &mut BrainStore,
    slug_src: &str,
    markdown: &str,
) -> Result<PathBuf> {
    std::fs::create_dir_all(&cfg.knowledge_dir)?;
    let path = cfg
        .knowledge_dir
        .join(format!("research-{}.md", slugify(slug_src)));
    std::fs::write(&path, markdown)?;
    let _ = rag::ingest_knowledge_dir(cfg, store, Some(&cfg.knowledge_dir));
    Ok(path)
}

/// Searches official public APIs only (crates.io, Stack Exchange, Wikipedia, or optional Tavily API).
/// Never scrapes consumer AI web UIs or bypasses anti-bot/CAPTCHAs. Requires Y/N user confirmation.
pub fn search_official_docs(
    cfg: &EvaConfig,
    store: &mut BrainStore,
    raw_query: &str,
    source: &str,
    save_to_rag: bool,
    confirm: ConfirmFn<'_>,
) -> Result<ResearchReport> {
    let (redacted_query, redaction_count) = redact_sensitive_text(raw_query);
    let q = redacted_query.trim();
    if q.is_empty() {
        bail!("Search query cannot be empty.");
    }

    let resolved_source = if source.eq_ignore_ascii_case("auto") {
        let l = q.to_lowercase();
        if l.contains("crate") || l.contains("rust") || l.contains("cargo") {
            "crates"
        } else if l.contains("error") || l.contains("exception") || l.contains("fix") {
            "stackoverflow"
        } else {
            "wikipedia"
        }
    } else {
        source
    };

    let proposal = ActionProposal {
        level: PermissionLevel::L3InstallOrUpdate,
        action: "web_research".into(),
        target: format!("official API: {}", resolved_source),
        details: format!(
            "Redacted {} secret(s). Outgoing query: \"{}\"",
            redaction_count, q
        ),
    };
    if !confirm(&proposal) {
        bail!("Web research cancelled by user.");
    }

    let agent = build_http_agent()?;
    let enc = url_encode(q);
    let hits: Vec<ResearchHit> = match resolved_source.to_lowercase().as_str() {
        "crates" | "docs_rs" => {
            let url = format!("https://crates.io/api/v1/crates?q={}&per_page=5", enc);
            let data: Value = agent
                .get(&url)
                .call()
                .map_err(|e| anyhow!("crates.io API failed: {}", e))?
                .into_json()?;
            data["crates"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|c| {
                            let name = c["name"].as_str().unwrap_or("");
                            ResearchHit {
                                source: "crates.io".into(),
                                title: format!("{} ({})", name, c["max_version"].as_str().unwrap_or("-")),
                                url: format!("https://docs.rs/{}", name),
                                snippet: c["description"].as_str().unwrap_or("").trim().to_string(),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        "stackoverflow" | "so" => {
            let url = format!(
                "https://api.stackexchange.com/2.3/search/advanced?order=desc&sort=relevance&site=stackoverflow&q={}&pagesize=5",
                enc
            );
            let data: Value = agent
                .get(&url)
                .call()
                .map_err(|e| anyhow!("Stack Exchange API failed: {}", e))?
                .into_json()?;
            data["items"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|item| ResearchHit {
                            source: "stackoverflow".into(),
                            title: strip_html_to_text(item["title"].as_str().unwrap_or("")),
                            url: item["link"].as_str().unwrap_or("").to_string(),
                            snippet: format!(
                                "score={} answered={}",
                                item["score"].as_i64().unwrap_or(0),
                                item["is_answered"].as_bool().unwrap_or(false)
                            ),
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        "tavily" => {
            let key = crate::providers::read_provider_key_from_credman("tavily")
                .or_else(|| std::env::var("TAVILY_API_KEY").ok())
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| {
                    anyhow!(
                        "Set TAVILY_API_KEY or run `eva provider set-key tavily` to use Tavily official search."
                    )
                })?;
            let data: Value = agent
                .post("https://api.tavily.com/search")
                .set("Content-Type", "application/json")
                .send_json(json!({
                    "api_key": key,
                    "query": q,
                    "max_results": 5
                }))
                .map_err(|e| anyhow!("Tavily API failed: {}", e))?
                .into_json()?;
            data["results"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|r| ResearchHit {
                            source: "tavily".into(),
                            title: r["title"].as_str().unwrap_or("").to_string(),
                            url: r["url"].as_str().unwrap_or("").to_string(),
                            snippet: r["content"].as_str().unwrap_or("").chars().take(240).collect(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        "wikipedia" | "wiki" => {
            let url = format!(
                "https://en.wikipedia.org/w/api.php?action=query&list=search&format=json&srlimit=5&srsearch={}",
                enc
            );
            let data: Value = agent
                .get(&url)
                .call()
                .map_err(|e| anyhow!("Wikipedia API failed: {}", e))?
                .into_json()?;
            data["query"]["search"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|item| {
                            let title = item["title"].as_str().unwrap_or("");
                            ResearchHit {
                                source: "wikipedia".into(),
                                title: title.to_string(),
                                url: format!("https://en.wikipedia.org/wiki/{}", title.replace(' ', "_")),
                                snippet: strip_html_to_text(item["snippet"].as_str().unwrap_or("")),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        other => bail!(
            "Unsupported official research source '{}'. Use auto, crates, stackoverflow, wikipedia, or tavily.",
            other
        ),
    };

    let markdown = {
        let mut lines = vec![format!("# Research: {} ({})", q, resolved_source), String::new()];
        for h in &hits {
            lines.push(format!("- **{}** — {} ({})", h.title, h.snippet, h.url));
        }
        lines.join("\n")
    };

    let cid = store.record_consultation(
        &format!("web research ({})", resolved_source),
        &format!("api:{}", resolved_source),
        q,
        &markdown,
        "pending_local_verification",
        "completed",
    )?;

    let saved_knowledge_path = if save_to_rag && !hits.is_empty() {
        Some(
            save_report_to_knowledge(cfg, store, q, &markdown)?
                .to_string_lossy()
                .to_string(),
        )
    } else {
        None
    };

    Ok(ResearchReport {
        source: resolved_source.to_string(),
        query: q.to_string(),
        hits,
        saved_knowledge_path,
        consultation_id: Some(cid),
    })
}

/// Explicitly blocks automated scraping of consumer AI web UIs (`chatgpt.com`, `gemini.google.com`,
/// `claude.ai`, etc.). Use official APIs (`eva provider`) or interactive companion windows instead.
pub fn is_consumer_ai_site(url: &str) -> bool {
    let lower = url.trim().to_lowercase();
    [
        "chatgpt.com",
        "chat.openai.com",
        "gemini.google.com",
        "claude.ai",
        "perplexity.ai",
        "poe.com",
        "copilot.microsoft.com",
    ]
    .iter()
    .any(|dom| lower.contains(dom))
}

fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = if let Some(r) = url.strip_prefix("https://") {
        ("https://", r)
    } else if let Some(r) = url.strip_prefix("http://") {
        ("http://", r)
    } else {
        return None;
    };
    let host = rest.split('/').next()?.split('?').next()?;
    Some(format!("{}{}", scheme, host))
}

fn resolve_href(base_url: &str, href: &str) -> Option<String> {
    let h = href.trim();
    if h.is_empty()
        || h.starts_with('#')
        || h.starts_with("javascript:")
        || h.starts_with("mailto:")
    {
        return None;
    }
    let clean = h.split('#').next().unwrap_or(h).trim();
    if clean.starts_with("http://") || clean.starts_with("https://") {
        return Some(clean.to_string());
    }
    let origin = origin_of(base_url)?;
    if clean.starts_with("//") {
        let scheme = if base_url.starts_with("https://") {
            "https:"
        } else {
            "http:"
        };
        return Some(format!("{}{}", scheme, clean));
    }
    if clean.starts_with('/') {
        return Some(format!("{}{}", origin, clean));
    }
    let base_dir = base_url.rfind('/').map(|i| &base_url[..=i]).unwrap_or(&origin);
    Some(format!("{}{}", base_dir, clean))
}

pub fn extract_same_origin_links(base_url: &str, html: &str) -> Vec<String> {
    let Some(base_orig) = origin_of(base_url) else {
        return Vec::new();
    };
    let mut links = Vec::new();
    let mut seen = BTreeSet::new();
    let lower = html.to_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("href=") {
        let start = pos + rel + 5;
        let rest = &html[start..];
        let quote = rest.chars().next();
        let val = match quote {
            Some('"') => rest[1..].split('"').next(),
            Some('\'') => rest[1..].split('\'').next(),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next(),
        };
        if let Some(raw_href) = val {
            if let Some(resolved) = resolve_href(base_url, raw_href) {
                if origin_of(&resolved).as_deref() == Some(base_orig.as_str())
                    && validate_public_url(&resolved).is_ok()
                    && seen.insert(resolved.clone())
                {
                    links.push(resolved);
                    if links.len() >= 30 {
                        break;
                    }
                }
            }
        }
        pos = start + 1;
    }
    links
}

/// Converts HTML into readable Markdown (headings, paragraphs, lists, code blocks, links, tables)
/// while dropping `<script>`, `<style>`, `<nav>`, `<header>`, `<footer>`, `<svg>`, and `<noscript>`.
pub fn html_to_markdown(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0usize;
    let mut in_tag = false;
    let mut tag_buf = String::new();
    let mut skip_until: Option<&str> = None;

    let skip_tags: &[(&str, &str)] = &[
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<nav", "</nav>"),
        ("<header", "</header>"),
        ("<footer", "</footer>"),
        ("<noscript", "</noscript>"),
        ("<svg", "</svg>"),
    ];

    while i < html.len() {
        let tail = &html[i..];
        if let Some(end_marker) = skip_until {
            if tail
                .get(..end_marker.len())
                .map_or(false, |s| s.eq_ignore_ascii_case(end_marker))
            {
                i += end_marker.len();
                skip_until = None;
                continue;
            }
            if let Some(ch) = tail.chars().next() {
                i += ch.len_utf8();
                continue;
            }
            break;
        }

        if !in_tag {
            let mut matched_skip = None;
            for (open, close) in skip_tags {
                if tail
                    .get(..open.len())
                    .map_or(false, |s| s.eq_ignore_ascii_case(open))
                {
                    let next_ch = tail.as_bytes().get(open.len()).copied();
                    if matches!(next_ch, None | Some(b' ') | Some(b'>') | Some(b'\n') | Some(b'\r')) {
                        matched_skip = Some((open.len(), *close));
                        break;
                    }
                }
            }
            if let Some((olen, close)) = matched_skip {
                skip_until = Some(close);
                i += olen;
                continue;
            }
        }

        let Some(ch) = tail.chars().next() else {
            break;
        };
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_lowercase();
            let tag_name = t.split_whitespace().next().unwrap_or("");
            match tag_name {
                "h1" => out.push_str("\n# "),
                "h2" => out.push_str("\n## "),
                "h3" | "h4" => out.push_str("\n### "),
                "/h1" | "/h2" | "/h3" | "/h4" | "/p" | "/div" | "/tr" | "br" | "br/" => {
                    out.push('\n');
                }
                "li" => out.push_str("\n- "),
                "pre" | "/pre" => out.push_str("\n```\n"),
                "code" | "/code" => out.push('`'),
                "td" | "th" => out.push_str(" | "),
                _ => out.push(' '),
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            out.push(ch);
        }
        i += ch.len_utf8();
    }

    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut clean_lines = Vec::new();
    let mut prev_blank = false;
    for raw_line in decoded.lines() {
        let collapsed = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            if !prev_blank && !clean_lines.is_empty() {
                clean_lines.push(String::new());
                prev_blank = true;
            }
        } else {
            clean_lines.push(collapsed);
            prev_blank = false;
        }
    }
    clean_lines.join("\n").trim().to_string()
}

pub fn find_edge_binary() -> Option<PathBuf> {
    [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

fn fetch_dom_with_headless_edge(url: &str) -> Result<String> {
    let Some(edge) = find_edge_binary() else {
        bail!("Microsoft Edge executable not found for headless JS rendering.");
    };
    let output = Command::new(edge)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--virtual-time-budget=3500",
            "--dump-dom",
            url,
        ])
        .output()?;
    if !output.status.success() {
        bail!(
            "Headless Edge failed for '{}': {}",
            url,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn check_robots_allowed(agent: &ureq::Agent, target_url: &str) -> bool {
    let Some(origin) = origin_of(target_url) else {
        return false;
    };
    let robots_url = format!("{}/robots.txt", origin);
    let Ok(resp) = agent.get(&robots_url).call() else {
        return true;
    };
    let Ok(txt) = resp.into_string() else {
        return true;
    };
    let path = target_url.strip_prefix(&origin).unwrap_or("/");
    let mut in_star = false;
    for line in txt.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let lower = l.to_lowercase();
        if let Some(ua) = lower.strip_prefix("user-agent:") {
            in_star = ua.trim() == "*";
            continue;
        }
        if in_star {
            if let Some(dis) = l.get(..9).filter(|s| s.eq_ignore_ascii_case("disallow:")) {
                let _ = dis;
                let rule = l[9..].trim();
                if !rule.is_empty() && path.starts_with(rule) {
                    return false;
                }
            }
        }
    }
    true
}

/// Fetches a single user-approved public documentation URL, renders cleanly to Markdown
/// (optionally via local headless Edge for JS docs), and optionally saves into RAG.
pub fn fetch_doc_url(
    cfg: &EvaConfig,
    store: &mut BrainStore,
    raw_url: &str,
    save_to_rag: bool,
    confirm: ConfirmFn<'_>,
) -> Result<(String, Option<String>)> {
    let url = validate_public_url(raw_url)?;
    let proposal = ActionProposal {
        level: PermissionLevel::L3InstallOrUpdate,
        action: "fetch_doc_url".into(),
        target: url.clone(),
        details: "Fetch public documentation page and strip HTML into plain text".into(),
    };
    if !confirm(&proposal) {
        bail!("URL fetch cancelled by user.");
    }

    let agent = build_http_agent()?;
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| anyhow!("Failed to fetch '{}': {}", url, e))?;
    let body = resp.into_string()?;
    let text = strip_html_to_text(&body);
    let excerpt: String = text.chars().take(4000).collect();

    let saved = if save_to_rag && !excerpt.is_empty() {
        let md = format!("# Fetched Doc: {}\n\n{}", url, excerpt);
        Some(
            save_report_to_knowledge(cfg, store, &url, &md)?
                .to_string_lossy()
                .to_string(),
        )
    } else {
        None
    };

    Ok((excerpt, saved))
}

/// Scrapes a public documentation or article webpage into clean redacted Markdown
/// (supporting optional headless Edge DOM extraction and Knowledge RAG indexing).
pub fn scrape_webpage(
    cfg: &EvaConfig,
    mut store_opt: Option<&mut BrainStore>,
    raw_url: &str,
    use_headless_edge: bool,
    save_to_rag: bool,
    confirm: ConfirmFn<'_>,
) -> Result<ScrapedPageReport> {
    let url = validate_public_url(raw_url)?;
    if is_consumer_ai_site(&url) {
        bail!("Refused to scrape consumer AI web UI '{}'. Use official BYOK APIs (`eva provider`) or open it manually in a companion window instead.", url);
    }

    let proposal = ActionProposal {
        level: PermissionLevel::L3InstallOrUpdate,
        action: "scrape_webpage".into(),
        target: url.clone(),
        details: format!(
            "Extract readable Markdown from public webpage (headless_edge={}, save_to_rag={})",
            use_headless_edge, save_to_rag
        ),
    };
    if !confirm(&proposal) {
        bail!("Web scraping cancelled by user.");
    }

    let agent = build_http_agent()?;
    if !check_robots_allowed(&agent, &url) {
        bail!("Blocked by target site's robots.txt policy for '{}'.", url);
    }

    let (raw_html, actually_headless) = if use_headless_edge {
        (fetch_dom_with_headless_edge(&url)?, true)
    } else {
        let html = agent
            .get(&url)
            .call()
            .map_err(|e| anyhow!("Failed to fetch '{}': {}", url, e))?
            .into_string()?;
        let quick_md = html_to_markdown(&html);
        if quick_md.len() < 160 && find_edge_binary().is_some() {
            match fetch_dom_with_headless_edge(&url) {
                Ok(rendered) => (rendered, true),
                Err(_) => (html, false),
            }
        } else {
            (html, false)
        }
    };

    let links = extract_same_origin_links(&url, &raw_html);
    let md_raw = html_to_markdown(&raw_html);
    let (clean_md, redactions) = redact_sensitive_text(&md_raw);
    let capped: String = clean_md.chars().take(12_000).collect();

    let saved_knowledge_path = if save_to_rag && !capped.is_empty() {
        let full_doc = format!("# Scraped: {}\n\n{}", url, capped);
        if let Some(ref mut st) = store_opt {
            Some(
                save_report_to_knowledge(cfg, st, &url, &full_doc)?
                    .to_string_lossy()
                    .to_string(),
            )
        } else {
            std::fs::create_dir_all(&cfg.knowledge_dir)?;
            let p = cfg
                .knowledge_dir
                .join(format!("research-{}.md", slugify(&url)));
            std::fs::write(&p, full_doc)?;
            Some(p.to_string_lossy().to_string())
        }
    } else {
        None
    };

    if let Some(st) = store_opt {
        let preview: String = capped.chars().take(800).collect();
        let _ = st.record_consultation(
            &format!("scrape {}", url),
            "web:scrape",
            &url,
            &preview,
            "scraped_markdown",
            "completed",
        );
    }

    Ok(ScrapedPageReport {
        url,
        used_headless_edge: actually_headless,
        markdown: capped,
        links_found: links.len(),
        redactions,
        saved_knowledge_path,
    })
}

/// Politely crawls up to `max_pages` (1..=6) same-origin documentation pages starting from `start_url`.
pub fn crawl_docs_site(
    cfg: &EvaConfig,
    mut store: Option<&mut BrainStore>,
    start_url: &str,
    max_pages: usize,
    save_to_rag: bool,
    confirm: ConfirmFn<'_>,
) -> Result<Vec<ScrapedPageReport>> {
    let entry = validate_public_url(start_url)?;
    if is_consumer_ai_site(&entry) {
        bail!("Refused to crawl consumer AI web UI '{}'.", entry);
    }
    let limit = max_pages.clamp(1, 6);
    let proposal = ActionProposal {
        level: PermissionLevel::L3InstallOrUpdate,
        action: "crawl_docs_site".into(),
        target: entry.clone(),
        details: format!(
            "Same-origin polite docs crawl (up to {} pages, respects robots.txt, save_to_rag={})",
            limit, save_to_rag
        ),
    };
    if !confirm(&proposal) {
        bail!("Docs crawl cancelled by user.");
    }

    let agent = build_http_agent()?;
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(entry);
    let mut results = Vec::new();

    while let Some(url) = queue.pop_front() {
        if results.len() >= limit || !visited.insert(url.clone()) {
            continue;
        }
        if !check_robots_allowed(&agent, &url) {
            continue;
        }
        let Ok(resp) = agent.get(&url).call() else {
            continue;
        };
        let Ok(raw_html) = resp.into_string() else {
            continue;
        };
        let links = extract_same_origin_links(&url, &raw_html);
        for l in &links {
            if !visited.contains(l) && queue.len() + results.len() < limit * 2 {
                queue.push_back(l.clone());
            }
        }
        let md_raw = html_to_markdown(&raw_html);
        let (clean_md, redactions) = redact_sensitive_text(&md_raw);
        let capped: String = clean_md.chars().take(12_000).collect();

        let saved_path = if save_to_rag && !capped.is_empty() {
            let full_doc = format!("# Scraped: {}\n\n{}", url, capped);
            if let Some(ref mut st) = store {
                save_report_to_knowledge(cfg, st, &url, &full_doc)
                    .ok()
                    .map(|p| p.to_string_lossy().to_string())
            } else {
                None
            }
        } else {
            None
        };

        results.push(ScrapedPageReport {
            url,
            used_headless_edge: false,
            markdown: capped,
            links_found: links.len(),
            redactions,
            saved_knowledge_path: saved_path,
        });
        thread::sleep(Duration::from_millis(300));
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_url_validation_blocks_ssrf_and_non_http() {
        assert!(validate_public_url("https://docs.rs/serde").is_ok());
        assert!(validate_public_url("http://127.0.0.1:18080/health").is_err());
        assert!(validate_public_url("http://localhost:8080").is_err());
        assert!(validate_public_url("http://169.254.169.254/latest").is_err());
        assert!(validate_public_url("http://172.16.0.5/admin").is_err());
        assert!(validate_public_url("http://192.168.1.1/router").is_err());
        assert!(validate_public_url("file:///C:/Windows/System32").is_err());
    }

    #[test]
    fn html_stripper_removes_scripts_styles_and_entities() {
        let raw = "<html><head><style>body{color:red}</style><script>alert(1)</script></head><body><h1>Docs &amp; Guide</h1><p>Use <code>cargo test</code>.</p></body></html>";
        let txt = strip_html_to_text(raw);
        assert_eq!(txt, "Docs & Guide Use cargo test .");
    }

    #[test]
    fn url_encoder_encodes_spaces_and_symbols() {
        assert_eq!(url_encode("rust borrow error"), "rust%20borrow%20error");
        assert_eq!(url_encode("c++"), "c%2B%2B");
    }

    #[test]
    fn markdown_scraper_blocks_consumer_ai_and_extracts_structure() {
        assert!(is_consumer_ai_site("https://chatgpt.com/c/123"));
        assert!(is_consumer_ai_site("https://gemini.google.com/app"));
        assert!(!is_consumer_ai_site("https://docs.rs/tauri/latest"));

        let html = "<html><head><nav>Menu Home</nav><script>var x=1;</script></head><body><h1>Tauri Guide</h1><p>Use <code>cargo test</code>.</p><ul><li>Step one</li><li>Step two</li></ul></body></html>";
        let md = html_to_markdown(html);
        assert!(md.contains("# Tauri Guide"));
        assert!(md.contains("`cargo test`"));
        assert!(md.contains("- Step one"));
        assert!(!md.contains("Menu Home"));
        assert!(!md.contains("var x=1"));

        let links = extract_same_origin_links(
            "https://docs.rs/eva/guide.html",
            r#"<a href="/eva/api.html">API</a> <a href="https://evil.com">Offsite</a> <a href="http://127.0.0.1">Local</a>"#,
        );
        assert_eq!(links, vec!["https://docs.rs/eva/api.html".to_string()]);
    }
}
