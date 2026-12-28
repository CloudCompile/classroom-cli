use crate::cdp::Page;
use crate::profile::{config_path, ClassroomError};
use crate::scrape::{Course, BASE};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

pub const JS_STREAM: &str = r#"(() => {
  const out = [];
  const seen = new Set();
  for (const el of document.querySelectorAll('[data-stream-item-id]')) {
    const id = el.getAttribute('data-stream-item-id');
    if (!id || seen.has(id)) continue;
    const text = (el.innerText || '').replace(/\s+/g, ' ').trim();
    if (!text || text.length < 20) continue;
    seen.add(id);
    const link = el.querySelector('a[href*="/details"]');
    out.push({id, text: text.slice(0, 400),
              href: link ? link.getAttribute('href') : ''});
  }
  return out;
})()"#;

static QUOTED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\W*?\w*\s*(Material|Assignment|Question):\s*"([^"]+)""#).unwrap()
});
static QUOTED_ANY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(Material|Assignment|Question):\s*"([^"]+)""#).unwrap());
static AUTHOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Created\s+(\w{3}\s+\d{1,2}|Yesterday|\d{1,2}:\d{2}\s*[AP]M)").unwrap()
});
static AUTHOR_BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^(?:\d+\+?\s+)?Post by\s+(.+?)\s+Created\s+.*?More options\s*").unwrap()
});
static LEADING_CREATED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Created\b.*?More options\s*").unwrap());

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Post {
    pub course: String,
    pub post_id: String,
    pub kind: String,
    pub title: String,
    pub created: String,
    pub href: String,
    pub text: String,
}

impl Post {
    pub fn key(&self) -> String {
        format!("{}::{}", self.course, self.post_id)
    }

    pub fn to_dict(&self) -> Value {
        json!({
            "course": self.course,
            "post_id": self.post_id,
            "kind": self.kind,
            "title": self.title,
            "created": self.created,
            "href": self.href,
            "key": self.key(),
            "text": self.text,
        })
    }
}

pub fn parse_post(course: &str, raw: &Value) -> Post {
    let text = raw
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (kind, title) = if let Some(cap) = QUOTED_RE
        .captures(&text)
        .or_else(|| QUOTED_ANY_RE.captures(&text))
    {
        (cap[1].to_lowercase(), cap[2].trim().to_string())
    } else {
        let mut body = AUTHOR_BLOCK_RE.replace(&text, "").trim().to_string();
        if body.is_empty() {
            body = text.clone();
        }
        body = LEADING_CREATED_RE.replace(&body, "").trim().to_string();
        let mut title: String = body
            .chars()
            .take(100)
            .collect::<String>()
            .trim()
            .to_string();
        if body.chars().count() > 100 {
            title = match title.rsplit_once(' ') {
                Some((first, _)) => format!("{}…", first),
                None => format!("{}…", title),
            };
        }
        ("announcement".to_string(), title)
    };
    let created = AUTHOR_RE
        .captures(&text)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let post_id = match raw.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    Post {
        course: course.to_string(),
        post_id,
        kind,
        title,
        created,
        href: raw
            .get("href")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        text,
    }
}

pub fn state_path() -> PathBuf {
    let cfg = config_path();
    match cfg.parent() {
        Some(parent) => parent.join("state.json"),
        None => PathBuf::from("state.json"),
    }
}

pub fn load_state() -> Map<String, Value> {
    let Ok(text) = fs::read_to_string(state_path()) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn save_state(state: &Map<String, Value>) -> Result<(), String> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {}", parent.display(), e))?;
    }
    let mut tmp = path.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let data = serde_json::to_string_pretty(state)
        .map_err(|e| format!("could not serialise watch state: {}", e))?;
    fs::write(&tmp, data).map_err(|e| format!("could not write {}: {}", tmp.display(), e))?;
    fs::rename(&tmp, &path).map_err(|e| format!("could not replace {}: {}", path.display(), e))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WatchResult {
    pub new: Vec<Post>,
    pub baseline: bool,
    pub scanned: usize,
    pub courses: usize,
}

impl WatchResult {
    pub fn to_dict(&self) -> Value {
        json!({
            "new": self.new.iter().map(Post::to_dict).collect::<Vec<_>>(),
            "baseline": self.baseline,
            "scanned": self.scanned,
            "courses": self.courses,
        })
    }
}

fn state_seen(state: &Map<String, Value>) -> Option<Vec<String>> {
    state.get("seen").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    })
}

pub fn diff(posts: &[Post], state: &Map<String, Value>, baseline: bool) -> WatchResult {
    let seen_opt = state_seen(state);
    if baseline || seen_opt.is_none() {
        return WatchResult {
            new: posts.to_vec(),
            baseline: true,
            scanned: posts.len(),
            courses: 0,
        };
    }
    let seen: HashSet<String> = seen_opt.unwrap_or_default().into_iter().collect();
    let fresh: Vec<Post> = posts
        .iter()
        .filter(|p| !seen.contains(&p.key()))
        .cloned()
        .collect();
    WatchResult {
        new: fresh,
        baseline: false,
        scanned: posts.len(),
        courses: 0,
    }
}

pub fn commit(posts: &[Post], state: &Map<String, Value>) -> Map<String, Value> {
    let mut keys = state_seen(state).unwrap_or_default();
    let mut known: HashSet<String> = keys.iter().cloned().collect();
    for p in posts {
        let key = p.key();
        if known.insert(key.clone()) {
            keys.push(key);
        }
    }
    if keys.len() > 8000 {
        keys = keys.split_off(keys.len() - 8000);
    }
    let mut next = state.clone();
    next.insert(
        "seen".to_string(),
        Value::Array(keys.into_iter().map(Value::String).collect()),
    );
    next.insert(
        "last_scan".to_string(),
        Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
    );
    next
}

pub fn scan_course(page: &mut dyn Page, course: &Course) -> Result<Vec<Post>, ClassroomError> {
    page.navigate(&format!("{}{}", BASE, course.href), 3.0)?;
    page.wait_for(
        r#"document.querySelectorAll('[data-stream-item-id]').length > 0
                    || /No posts|Nothing/.test(document.body.innerText)"#,
        25.0,
    );
    let raw = page.js(JS_STREAM)?;
    let mut out = Vec::new();
    for r in raw.as_array().cloned().unwrap_or_default() {
        let id = match r.get("id") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => continue,
        };
        let mut post = parse_post(&course.name, &r);
        post.post_id = id;
        out.push(post);
    }
    Ok(out)
}

pub fn scan(page: &mut dyn Page, courses: &[Course]) -> Vec<Post> {
    let mut out = Vec::new();
    for course in courses {
        if let Ok(posts) = scan_course(page, course) {
            out.extend(posts);
        }
    }
    out
}

pub fn process_posts(
    posts: Vec<Post>,
    course_count: usize,
    baseline: bool,
    save: bool,
) -> Result<WatchResult, String> {
    let state = load_state();
    let mut result = diff(&posts, &state, baseline);
    result.courses = course_count;
    if save {
        save_state(&commit(&posts, &state))?;
    }
    Ok(result)
}

pub fn watch_once(
    page: &mut dyn Page,
    courses: &[Course],
    baseline: bool,
    save: bool,
) -> Result<WatchResult, String> {
    let posts = scan(page, courses);
    process_posts(posts, courses.len(), baseline, save)
}

pub fn format_new(posts: &[Post]) -> String {
    posts
        .iter()
        .map(|p| format!("{}\t{}\t{}\t{}", p.kind, p.course, p.title, p.href))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn watch_loop<F, G, S>(
    page: &mut dyn Page,
    mut courses_fn: F,
    interval: f64,
    mut on_new: G,
    iterations: Option<usize>,
    mut stop_when: S,
) where
    F: FnMut() -> Vec<Course>,
    G: FnMut(&[Post]),
    S: FnMut() -> bool,
{
    let mut rounds = 0usize;
    let mut first = true;
    loop {
        let courses = courses_fn();
        let result = match watch_once(page, &courses, first, true) {
            Ok(result) => result,
            Err(e) => {
                eprintln!("watch: {}", e);
                return;
            }
        };
        first = false;
        if !result.baseline && !result.new.is_empty() {
            on_new(&result.new);
        }
        rounds += 1;
        if let Some(limit) = iterations {
            if rounds >= limit {
                return;
            }
        }
        if stop_when() {
            return;
        }
        let interval = if interval.is_finite() {
            interval.max(1.0)
        } else {
            300.0
        };
        std::thread::sleep(Duration::from_secs_f64(interval));
    }
}
