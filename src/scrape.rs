use crate::cdp::Page;
use crate::profile::ClassroomError;
use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Value};
use std::sync::LazyLock;

pub const BASE: &str = "https://classroom.google.com";

const LEAVES: &str = r#"
const leaves = el => [...el.querySelectorAll('*')]
  .filter(e => !e.children.length)
  .map(e => (e.textContent || '').replace(/\u00a0/g, ' ').trim())
  .filter(Boolean);
"#;

pub fn js_courses() -> String {
    format!(
        r#"(() => {{
  {leaves}
  const out = [];
  for (const li of document.querySelectorAll('li[data-course-id]')) {{
    const link = li.querySelector('a[href^="/c/"]');
    if (!link) continue;
    const L = leaves(li);
    const dueIdx = L.findIndex(t => /^(Due |No work due soon)/.test(t));
    const middle = dueIdx > 0 ? L.slice(1, dueIdx) : L.slice(1, 3);
    const isTeacher = t => /,/.test(t);
    out.push({{
      name: L[0] || '',
      section: middle.filter(t => !isTeacher(t)).join(' '),
      teacher: middle.filter(isTeacher).join(' ') || middle[middle.length - 1] || '',
      href: link.getAttribute('href'),
      course_id: li.getAttribute('data-course-id'),
      next: (() => {{
        if (dueIdx < 0) return '';
        if (/^No work due soon/.test(L[dueIdx])) return '';
        const tail = L.slice(dueIdx + 1).filter(t => !/^[A-Z],/.test(t) && !/^Woohoo/.test(t));
        return [L[dueIdx], tail[0] || ''].filter(Boolean).join(' · ');
      }})(),
    }});
  }}
  return out;
}})()"#,
        leaves = LEAVES
    )
}

pub fn js_assignments() -> String {
    format!(
        r#"(() => {{
  {leaves}
  const seen = new Set();
  const out = [];
  for (const a of document.querySelectorAll('a[href*="/a/"][href*="details"]')) {{
    const href = a.getAttribute('href');
    if (seen.has(href)) continue;
    let li = a; while (li && li.tagName !== 'LI') li = li.parentElement;
    const scope = li || a;
    const L = leaves(a);
    const icon = L[0] && L[0].length < 20 ? L[0] : '';
    const title = (icon ? L[1] : L[0]) || '';
    if (!title) continue;
    const rest = icon ? L.slice(2) : L.slice(1);
    const course = rest[0] || '';
    const dueText = rest.slice(1).join(' ');
    const scopeText = (scope.innerText || '').replace(/\s+/g, ' ');
    const pts = scopeText.match(/(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)/);
    const grade = scopeText.match(/\b([A-F])\b(?=\s|$)/);
    seen.add(href);
    out.push({{
      href, icon, title, course, due_text: dueText,
      points: pts ? pts[1] + '/' + pts[2] : '',
      grade: grade ? grade[1] : '',
      turned_in: /Turn in|Assigned|Missing|Done/i.test(scopeText) ? '' : '',
    }});
  }}
  return out;
}})()"#,
        leaves = LEAVES
    )
}

pub fn js_classwork() -> String {
    format!(
        r#"(() => {{
  {leaves}
  const out = [];
  for (const row of document.querySelectorAll('[jsname="tdoU3e"]')) {{
    const L = leaves(row);
    const kind = (L[0] || '').toLowerCase();
    const icon = L[1] || '';
    const title = L[2] || '';
    const dates = [...new Set(L.filter(t => /^(Posted|Due|Published)\b/.test(t)))];
    out.push({{kind, icon, title, dates, text: (row.innerText || '').replace(/\s+/g, ' ') }});
  }}
  return out;
}})()"#,
        leaves = LEAVES
    )
}

pub fn js_detail() -> String {
    format!(
        r#"(() => {{
  {leaves}
  const body = (document.body.innerText || '');
  const pageTitle = (document.title || '').replace(/\s*-\s*Classroom$/, '').trim();
  const text = leaves(document.body);
  const points = body.match(/(\d+(?:\.\d+)?)\s*points?/i);
  const pointsLine = body.match(/(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)/);
  const due = body.match(/Due\s+([A-Z][a-z]{{2}}\s+\d{{1,2}}(?:,\s*\d{{4}})?|\d{{1,2}}\/\d{{1,2}}(?:\/\d{{2,4}})?)/);
  const states = ['Assigned', 'Turned in', 'Missing', 'Graded', 'Returned', 'Not accepting work']
    .filter(s => new RegExp('\\b' + s + '\\b', 'i').test(body));
  const attachments = [...document.querySelectorAll('a[href*="docs.google.com"], a[href*="drive.google.com"]')]
    .map(a => (a.innerText || '').trim()).filter(Boolean);
  const links = [...document.querySelectorAll('a[href^="http"]')]
    .map(a => a.getAttribute('href')).filter(h => h && !/google\.com\/(?!docs|drive)/.test(h));
  return {{
    title: pageTitle,
    points: pointsLine ? pointsLine[1] + '/' + pointsLine[2] : (points ? points[1] : ''),
    due_text: due ? 'Due ' + due[1] : '',
    states,
    attachments: [...new Set(attachments)].slice(0, 10),
    links: [...new Set(links)].slice(0, 10),
    text: text.slice(0, 200),
  }};
}})()"#,
        leaves = LEAVES
    )
}

fn serialize_opt_date<S: Serializer>(value: &Option<NaiveDate>, s: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(d) => s.serialize_str(&d.format("%Y-%m-%d").to_string()),
        None => s.serialize_none(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Course {
    pub name: String,
    pub href: String,
    #[serde(default)]
    pub course_id: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub teacher: String,
    #[serde(default)]
    pub next: String,
}

impl Course {
    pub fn path(&self) -> String {
        if self.href.starts_with('/') {
            self.href.clone()
        } else {
            format!("/{}", self.href)
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Assignment {
    pub title: String,
    pub course: String,
    pub href: String,
    #[serde(default)]
    pub due_text: String,
    #[serde(serialize_with = "serialize_opt_date")]
    pub due: Option<NaiveDate>,
    #[serde(default)]
    pub points: String,
    #[serde(default)]
    pub grade: String,
    pub kind: String,
    #[serde(default)]
    pub states: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub links: Vec<String>,
}

impl Assignment {
    pub fn new(
        title: impl Into<String>,
        course: impl Into<String>,
        href: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            course: course.into(),
            href: href.into(),
            due_text: String::new(),
            due: None,
            points: String::new(),
            grade: String::new(),
            kind: "assignment".to_string(),
            states: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
        }
    }

    pub fn url(&self) -> String {
        format!("{}{}", BASE, self.href)
    }

    pub fn course_id(&self) -> String {
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/c/([^/]+)").unwrap());
        RE.captures(&self.href)
            .map(|c| c[1].to_string())
            .unwrap_or_default()
    }

    pub fn overdue(&self) -> bool {
        match self.due {
            Some(d) => d < chrono::Local::now().date_naive(),
            None => false,
        }
    }

    pub fn to_dict(&self) -> Value {
        json!({
            "title": self.title,
            "course": self.course,
            "url": self.url(),
            "due": self.due.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "due_text": self.due_text,
            "points": self.points,
            "grade": self.grade,
            "kind": self.kind,
            "states": self.states,
            "attachments": self.attachments,
            "links": self.links,
        })
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct ClassworkItem {
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub dates: String,
    #[serde(default)]
    pub icon: String,
}

impl ClassworkItem {
    pub fn to_dict(&self) -> Value {
        json!({"title": self.title, "kind": self.kind, "dates": self.dates, "icon": self.icon})
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn month_number(name: &str) -> Option<u32> {
    let key = name.get(..3)?.to_lowercase();
    MONTHS.iter().position(|m| *m == key).map(|i| i as u32 + 1)
}

pub fn parse_due(text: &str, today: Option<NaiveDate>) -> Option<NaiveDate> {
    static WEEKDAY_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b").unwrap()
    });
    static ANY_MONTH_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)").unwrap()
    });
    static MONTH_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b([a-z]{3})[a-z]*\.?\s+(\d{1,2})(?:,\s*(\d{4}))?").unwrap());
    static SLASH_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(\d{1,2})/(\d{1,2})(?:/(\d{2,4}))?\b").unwrap());

    let today = today.unwrap_or_else(|| chrono::Local::now().date_naive());
    if text.is_empty() {
        return None;
    }
    let low = text.to_lowercase();
    if low.contains("yesterday") {
        return Some(today - Duration::days(1));
    }
    if low.contains("today") {
        return Some(today);
    }
    if let Some(cap) = WEEKDAY_RE.captures(&low) {
        if !ANY_MONTH_RE.is_match(&low) {
            let want = DAYS
                .iter()
                .position(|d| *d == &cap[1])
                .map(|i| i as i64)
                .unwrap_or(0);
            let today_wd = today.weekday().num_days_from_monday() as i64;
            let back = ((today_wd - want) % 7 + 7) % 7;
            return Some(today - Duration::days(back));
        }
    }
    if let Some(cap) = MONTH_RE.captures(&low) {
        if let Some(month) = month_number(&cap[1]) {
            let year = match cap.get(3) {
                Some(y) => y.as_str().parse::<i32>().unwrap_or(today.year()),
                None => today.year(),
            };
            let day = cap[2].parse::<u32>().unwrap_or(0);
            let mut d = NaiveDate::from_ymd_opt(year, month, day)?;
            if cap.get(3).is_none() && d < today - Duration::days(120) {
                d = NaiveDate::from_ymd_opt(year + 1, month, day)?;
            }
            return Some(d);
        }
    }
    if let Some(cap) = SLASH_RE.captures(&low) {
        let month = cap[1].parse::<u32>().unwrap_or(0);
        let day = cap[2].parse::<u32>().unwrap_or(0);
        let mut year = match cap.get(3) {
            Some(y) => y.as_str().parse::<i32>().unwrap_or(today.year()),
            None => today.year(),
        };
        if year < 100 {
            year += 2000;
        }
        return NaiveDate::from_ymd_opt(year, month, day);
    }
    None
}

pub fn parse_points(text: &str) -> (Option<f64>, Option<f64>) {
    static FRACTION_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*/\s*(\d+(?:\.\d+)?)").unwrap());
    static POINTS_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*points?").unwrap());
    if text.is_empty() {
        return (None, None);
    }
    if let Some(cap) = FRACTION_RE.captures(text) {
        return (cap[1].parse().ok(), cap[2].parse().ok());
    }
    if let Some(cap) = POINTS_RE.captures(text) {
        return (None, cap[1].parse().ok());
    }
    (None, None)
}

pub fn settle(page: &mut dyn Page, marker: &str) {
    let literal = serde_json::to_string(marker).unwrap_or_else(|_| "\"\"".to_string());
    let predicate = format!(
        "document.body && document.body.innerText.includes({})",
        literal
    );
    page.wait_for(&predicate, 25.0);
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn arr_strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn courses(page: &mut dyn Page) -> Result<Vec<Course>, ClassroomError> {
    page.navigate(&format!("{}/h", BASE), 2.5)?;
    settle(page, "Classes");
    let raw = page.js(&js_courses())?;
    let mut out = Vec::new();
    for r in raw.as_array().cloned().unwrap_or_default() {
        let name = str_field(&r, "name");
        if name.is_empty() {
            continue;
        }
        out.push(Course {
            name,
            href: str_field(&r, "href"),
            course_id: str_field(&r, "course_id"),
            section: str_field(&r, "section"),
            teacher: str_field(&r, "teacher"),
            next: str_field(&r, "next"),
        });
    }
    Ok(out)
}

fn assignments_from(page: &mut dyn Page, path: &str) -> Result<Vec<Assignment>, ClassroomError> {
    page.navigate(&format!("{}{}", BASE, path), 2.5)?;
    page.wait_for(
        r#"document.querySelectorAll('a[href*="/a/"][href*="/details"]').length > 0 || /Nothing on your to-do list|Woohoo|Nothing due/.test(document.body.innerText)"#,
        20.0,
    );
    let raw = page.js(&js_assignments())?;
    let mut out = Vec::new();
    for r in raw.as_array().cloned().unwrap_or_default() {
        let due_text = str_field(&r, "due_text");
        let due = parse_due(&due_text, None);
        let icon = str_field(&r, "icon");
        let kind = if icon.is_empty() {
            "assignment".to_string()
        } else {
            icon
        };
        out.push(Assignment {
            title: str_field(&r, "title"),
            course: str_field(&r, "course"),
            href: str_field(&r, "href"),
            due_text,
            due,
            points: str_field(&r, "points"),
            grade: str_field(&r, "grade"),
            kind,
            states: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
        });
    }
    Ok(out)
}

pub fn missing(page: &mut dyn Page) -> Result<Vec<Assignment>, ClassroomError> {
    assignments_from(page, "/a/missing/all")
}

pub fn todo(page: &mut dyn Page) -> Result<Vec<Assignment>, ClassroomError> {
    assignments_from(page, "/a/not-turned-in/all")
}

pub fn done(page: &mut dyn Page) -> Result<Vec<Assignment>, ClassroomError> {
    assignments_from(page, "/a/done/all")
}

pub fn course_assignments(course: &Course) -> String {
    let last = course
        .href
        .trim_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    format!("/a/not-turned-in/{}", last)
}

pub fn classwork(
    page: &mut dyn Page,
    course: &Course,
) -> Result<Vec<ClassworkItem>, ClassroomError> {
    let cid = course
        .href
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    page.navigate(&format!("{}/w/{}/t/all", BASE, cid), 2.5)?;
    settle(page, "Classwork");
    page.wait_for(
        r#"document.querySelectorAll('[jsname="tdoU3e"]').length > 0 || /No work|Nothing/.test(document.body.innerText)"#,
        20.0,
    );
    page.wait_for(
        r#"document.querySelectorAll('[jsname="tdoU3e"]').length > 0
                    || /No work|Nothing posted/.test(document.body.innerText)"#,
        20.0,
    );
    let raw = page.js(&js_classwork())?;
    let mut out = Vec::new();
    for r in raw.as_array().cloned().unwrap_or_default() {
        let title = str_field(&r, "title");
        if title.is_empty() {
            continue;
        }
        let dates = arr_strings(r.get("dates")).join(" · ");
        out.push(ClassworkItem {
            title,
            kind: str_field(&r, "kind"),
            dates,
            icon: str_field(&r, "icon"),
        });
    }
    Ok(out)
}

pub fn detail(
    page: &mut dyn Page,
    mut assignment: Assignment,
) -> Result<Assignment, ClassroomError> {
    page.navigate(&assignment.url(), 2.5)?;
    page.wait_for(
        r#"/Your work|Turn in|Assigned|No work/.test(document.body.innerText)"#,
        25.0,
    );
    let raw = page.js(&js_detail())?;
    let title = str_field(&raw, "title");
    if !title.is_empty() {
        assignment.title = title;
    }
    let points = str_field(&raw, "points");
    if !points.is_empty() {
        assignment.points = points;
    }
    let due_text = str_field(&raw, "due_text");
    if !due_text.is_empty() {
        if assignment.due_text.is_empty() {
            assignment.due_text = due_text.clone();
        }
        if assignment.due.is_none() {
            assignment.due = parse_due(&due_text, None);
        }
    }
    assignment.states = arr_strings(raw.get("states"));
    assignment.attachments = arr_strings(raw.get("attachments"));
    assignment.links = arr_strings(raw.get("links"));
    Ok(assignment)
}
