use crate::cdp::Page;
use crate::profile::ClassroomError;
use crate::scrape::{settle, Course, BASE};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const DRIVE_VIEW: &str = "https://drive.google.com/file/d/{}/view";

pub const JS_DRIVE_LINKS: &str = r#"(() => {
  const out = new Set();
  for (const a of document.querySelectorAll('a[href*="docs.google.com"], a[href*="drive.google.com"]')) {
    out.add(a.getAttribute('href'));
  }
  for (const el of document.querySelectorAll('[data-drive-id], [data-id]')) {
    const id = el.getAttribute('data-drive-id') || el.getAttribute('data-id');
    if (id && /^[\w-]{20,}$/.test(id)) out.add('drive-id:' + id);
  }
  return [...out];
})()"#;

pub const JS_DRIVE_TEXT: &str = r#"(() => {
  const text = el => (el.innerText || '').replace(/\u00a0/g, ' ');
  const blocks = [...document.querySelectorAll('div,span')]
    .map(el => ({ el, n: text(el).length }))
    .filter(x => x.n > 200)
    .sort((a, b) => b.n - a.n);
  const body = blocks.length ? text(blocks[0].el) : text(document.body);
  return {
    url: location.href,
    title: (document.title || '').replace(/\s*-\s*Google (Drive|Docs)$/, '').trim(),
    text: body,
    signed_out: /accounts\.google\.com|myaccount\.google\.com|google\.com\/account/.test(location.href),
  };
})()"#;

static CHROME_NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(Move|File|View|Tools|Help|More|Open with Google Docs|Share|Page|/\s*$|Printing not yet available|Full screen|Zoom out|Zoom in|Page zoom control|Hide file header|Page \d+ of \d+|Skip to main content)\s*$",
    )
    .unwrap()
});

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct DriveFile {
    pub file_id: String,
    pub kind: String,
    pub url: String,
    pub name: String,
}

impl DriveFile {
    pub fn to_dict(&self) -> Value {
        json!({"file_id": self.file_id, "kind": self.kind, "url": self.url, "name": self.name})
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Attachment {
    pub name: String,
    pub files: Vec<DriveFile>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub error: String,
}

impl Attachment {
    pub fn to_dict(&self) -> Value {
        json!({
            "name": self.name,
            "files": self.files.iter().map(DriveFile::to_dict).collect::<Vec<_>>(),
            "text": self.text,
            "error": self.error,
        })
    }
}

static ID_PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"docs\.google\.com/document/d/([A-Za-z0-9_-]{20,})").unwrap(),
            "doc",
        ),
        (
            Regex::new(r"docs\.google\.com/spreadsheets/d/([A-Za-z0-9_-]{20,})").unwrap(),
            "sheet",
        ),
        (
            Regex::new(r"docs\.google\.com/presentation/d/([A-Za-z0-9_-]{20,})").unwrap(),
            "slide",
        ),
        (
            Regex::new(r"drive\.google\.com/file/d/([A-Za-z0-9_-]{20,})").unwrap(),
            "file",
        ),
        (
            Regex::new(r"drive\.google\.com/drive/folders/([A-Za-z0-9_-]{20,})").unwrap(),
            "folder",
        ),
        (
            Regex::new(r"drive\.google\.com/open\?id=([A-Za-z0-9_-]{20,})").unwrap(),
            "file",
        ),
    ]
});

pub fn parse_drive_links(links: &[String]) -> Vec<DriveFile> {
    let mut out: Vec<DriveFile> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for link in links {
        if let Some(fid) = link.strip_prefix("drive-id:") {
            if seen.insert(fid.to_string()) {
                out.push(DriveFile {
                    file_id: fid.to_string(),
                    kind: "file".to_string(),
                    url: DRIVE_VIEW.replace("{}", fid),
                    name: String::new(),
                });
            }
            continue;
        }
        for (pattern, kind) in ID_PATTERNS.iter() {
            if let Some(cap) = pattern.captures(link) {
                let fid = cap[1].to_string();
                if seen.insert(fid.clone()) {
                    out.push(DriveFile {
                        file_id: fid,
                        kind: kind.to_string(),
                        url: link.clone(),
                        name: String::new(),
                    });
                }
            }
        }
    }
    out
}

pub const JS_ROWS: &str = r#"[...document.querySelectorAll('[jsname="tdoU3e"]')]
                 .map(r => (r.innerText || '').replace(/\s+/g, ' ').trim())"#;

pub fn classwork_rows(page: &mut dyn Page) -> Result<Vec<String>, ClassroomError> {
    page.wait_for(
        r#"document.querySelectorAll('[jsname="tdoU3e"]').length > 0
                    || /No work|Nothing posted/.test(document.body.innerText)"#,
        20.0,
    );
    let raw = page.js(JS_ROWS)?;
    Ok(raw
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

pub fn classwork_rows_for_course(
    page: &mut dyn Page,
    course: &Course,
) -> Result<Vec<String>, ClassroomError> {
    let cid = cid_for(course);
    page.navigate(&format!("{}/w/{}/t/all", BASE, cid), 2.5)?;
    settle(page, "Classwork");
    classwork_rows(page)
}

fn links_after_click(page: &mut dyn Page) -> Result<Vec<String>, ClassroomError> {
    let raw = page.js(JS_DRIVE_LINKS)?;
    Ok(raw
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

pub fn js_click_row(index: usize) -> String {
    format!(
        r#"(() => {{
      const rows = [...document.querySelectorAll('[jsname="tdoU3e"]')];
      const row = rows[{}];
      if (row) row.click();
      return true;
    }})()"#,
        index
    )
}

pub fn open_classwork_item(
    page: &mut dyn Page,
    course: &Course,
    match_: &str,
) -> Result<Vec<DriveFile>, ClassroomError> {
    let rows = classwork_rows_for_course(page, course)?;
    let needle = match_.trim().to_lowercase();
    let hits: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    let Some(&idx) = hits.first() else {
        return Err(ClassroomError::other(format!(
            "no classwork item matching '{}' in {}",
            match_, course.name
        )));
    };
    let before: HashSet<String> = links_after_click(page)?.into_iter().collect();
    let _ = page.js(&js_click_row(idx))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut files: Vec<DriveFile> = Vec::new();
    let mut last_links: Vec<String> = Vec::new();
    while Instant::now() < deadline {
        last_links = links_after_click(page)?;
        let fresh: Vec<String> = last_links
            .iter()
            .filter(|ln| !before.contains(*ln))
            .cloned()
            .collect();
        files = parse_drive_links(&fresh);
        if !files.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    if files.is_empty() {
        let current = links_after_click(page).unwrap_or(last_links);
        files = parse_drive_links(&current);
    }
    Ok(files)
}

pub fn read_drive_file(
    page: &mut dyn Page,
    file_id: &str,
    _kind: &str,
) -> Result<(String, String), ClassroomError> {
    let url = DRIVE_VIEW.replace("{}", file_id);
    page.navigate(&url, 4.0)?;
    let raw = page.js(JS_DRIVE_TEXT)?;
    if raw
        .get("signed_out")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(ClassroomError::other(
            "Drive redirected to the sign-in page while reading the file",
        ));
    }
    let title = raw
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let text = clean_viewer_text(raw.get("text").and_then(Value::as_str).unwrap_or(""));
    if text.is_empty() {
        return Err(ClassroomError::other(format!(
            "could not read file {}: Drive rendered no text (it may be image-only or not shared with this account)",
            file_id
        )));
    }
    Ok((title, text))
}

pub fn clean_viewer_text(text: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    for line in text.lines() {
        let ln = line.trim_end();
        let s = ln.trim();
        if s.is_empty() {
            kept.push(String::new());
            continue;
        }
        if CHROME_NOISE.is_match(s) {
            continue;
        }
        kept.push(s.to_string());
    }
    let mut out: Vec<String> = Vec::new();
    let mut blank = 0usize;
    for ln in kept {
        if ln.is_empty() {
            blank += 1;
            if blank <= 1 && !out.is_empty() {
                out.push(String::new());
            }
        } else {
            blank = 0;
            out.push(ln);
        }
    }
    out.join("\n").trim().to_string()
}

pub fn cid_for(course: &Course) -> String {
    course
        .href
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}
