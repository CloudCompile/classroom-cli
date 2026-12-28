use chrono::{Datelike, Duration, NaiveDate, Weekday};
use regex::Regex;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use std::sync::LazyLock;

const DAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn serialize_opt_date<S: Serializer>(value: &Option<NaiveDate>, s: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(d) => s.serialize_str(&d.format("%Y-%m-%d").to_string()),
        None => s.serialize_none(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedAssignment {
    pub title: String,
    #[serde(serialize_with = "serialize_opt_date")]
    pub due: Option<NaiveDate>,
    pub due_text: String,
    #[serde(serialize_with = "serialize_opt_date")]
    pub day: Option<NaiveDate>,
    pub details: String,
    pub needs_review: bool,
    pub reason: String,
}

impl ParsedAssignment {
    pub fn to_dict(&self) -> Value {
        json!({
            "title": self.title,
            "due": self.due.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "due_text": self.due_text,
            "day": self.day.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "details": self.details,
            "needs_review": self.needs_review,
            "reason": self.reason,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedWeek {
    pub title: String,
    #[serde(serialize_with = "serialize_opt_date")]
    pub week_of: Option<NaiveDate>,
    pub term: String,
    pub assignments: Vec<ParsedAssignment>,
    pub unparsed: Vec<String>,
}

impl ParsedWeek {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            week_of: None,
            term: String::new(),
            assignments: Vec::new(),
            unparsed: Vec::new(),
        }
    }

    pub fn to_dict(&self) -> Value {
        json!({
            "title": self.title,
            "week_of": self.week_of.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "term": self.term,
            "assignments": self.assignments.iter().map(ParsedAssignment::to_dict).collect::<Vec<_>>(),
            "unparsed": self.unparsed,
        })
    }
}

static DAY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(monday|tuesday|wednesday|thursday|friday|saturday|sunday)$").unwrap()
});
static DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2})/(\d{1,2})(?:/(\d{2,4}))?$").unwrap());
static WEEK_OF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)Week of\s+([A-Za-z]+)\s+(\d{1,2})(?:\s*[-\u{2013}]\s*(\d{1,2}))?,?\s*(\d{4})")
        .unwrap()
});
static QF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d(?:st|nd|rd|th))\s+(Quarter|Semester)\b").unwrap());
static DUE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\bdu(?:e|ed)?\b[^.;]{0,60}?(monday|tuesday|wednesday|thursday|friday|saturday|sunday|\d{1,2}/\d{1,2})\b",
    )
    .unwrap()
});
static DANGLING_DUE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bdue\b[^.;]{0,60}$").unwrap());
static NOISE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(Page \d+ of \d+|1|\d{4}-\d{2}-\d{2}.*)$").unwrap());
static HEADER_DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2})-(\d{1,2})-(\d{2,4})").unwrap());

fn month_number(name: &str) -> Option<u32> {
    let key = name.get(..3)?.to_lowercase();
    [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| *m == key)
    .map(|i| i as u32 + 1)
}

fn weekday_index(name: &str) -> Option<usize> {
    let lower = name.to_lowercase();
    DAYS.iter().position(|d| *d == lower)
}

fn next_weekday(from_day: NaiveDate, name: &str) -> NaiveDate {
    let want = weekday_index(name).unwrap_or(0) as i64;
    let delta = (want - from_day.weekday().num_days_from_monday() as i64).rem_euclid(7);
    from_day + Duration::days(if delta == 0 { 7 } else { delta })
}

fn clean_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let s = raw.trim();
        if s.is_empty() || NOISE_RE.is_match(s) {
            continue;
        }
        out.push(s.to_string());
    }
    out
}

fn week_start(title: &str, lines: &[String]) -> Option<NaiveDate> {
    for line in lines.iter().take(8) {
        if let Some(cap) = WEEK_OF_RE.captures(line) {
            if let Some(month) = month_number(&cap[1]) {
                let year = cap[4].parse::<i32>().ok()?;
                let day = cap[2].parse::<u32>().ok()?;
                if let Some(d) = NaiveDate::from_ymd_opt(year, month, day) {
                    return Some(d);
                }
            }
        }
    }
    if let Some(cap) = HEADER_DATE_RE.captures(title) {
        let month = cap[1].parse::<u32>().ok()?;
        let day = cap[2].parse::<u32>().ok()?;
        let mut year = cap[3].parse::<i32>().ok()?;
        if year < 100 {
            year += 2000;
        }
        return NaiveDate::from_ymd_opt(year, month, day);
    }
    None
}

fn split_days(
    lines: &[String],
    week_start_date: Option<NaiveDate>,
) -> Vec<(Option<NaiveDate>, Vec<String>)> {
    let mut chunks: Vec<(Option<NaiveDate>, Vec<String>)> = Vec::new();
    let mut current_day: Option<NaiveDate> = None;
    let mut current: Vec<String> = Vec::new();
    let mut pending_day: Option<String> = None;

    let flush = |chunks: &mut Vec<(Option<NaiveDate>, Vec<String>)>,
                 current: &mut Vec<String>,
                 current_day: Option<NaiveDate>| {
        if !current.is_empty() || current_day.is_some() {
            chunks.push((current_day, std::mem::take(current)));
        }
    };

    for (i, line) in lines.iter().enumerate() {
        if DAY_RE.is_match(line) {
            flush(&mut chunks, &mut current, current_day);
            pending_day = Some(line.to_lowercase());
            current_day = None;
            let next = lines.get(i + 1).map(String::as_str).unwrap_or("");
            if let Some(cap) = DATE_RE.captures(next) {
                let month = cap[1].parse::<u32>().unwrap_or(0);
                let day = cap[2].parse::<u32>().unwrap_or(0);
                let mut year = match cap.get(3) {
                    Some(y) => y.as_str().parse::<i32>().unwrap_or(0),
                    None => week_start_date
                        .map(|d| d.year())
                        .unwrap_or_else(|| chrono::Local::now().date_naive().year()),
                };
                if year < 100 {
                    year += 2000;
                }
                current_day = NaiveDate::from_ymd_opt(year, month, day);
            }
            if current_day.is_none() {
                if let (Some(ws), Some(pending)) = (week_start_date, pending_day.as_deref()) {
                    if let Some(want) = weekday_index(pending) {
                        let delta = (want as i64 - ws.weekday().num_days_from_monday() as i64)
                            .rem_euclid(7);
                        current_day = Some(ws + Duration::days(delta));
                    }
                }
            }
            continue;
        }
        if DATE_RE.is_match(line) && pending_day.is_some() {
            continue;
        }
        current.push(line.clone());
    }
    flush(&mut chunks, &mut current, current_day);
    chunks.into_iter().filter(|(_, c)| !c.is_empty()).collect()
}

struct DueMatch {
    start: usize,
    end: usize,
    token: String,
}

fn trim_punct(s: &str) -> String {
    s.trim_matches(|c: char| matches!(c, ' ' | ':' | ';' | ',' | '-'))
        .to_string()
}

fn guess_title(head: &str) -> String {
    let trimmed = trim_punct(head);
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.chars().take(160).collect()
}

pub fn parse_week(text: &str, title: &str) -> ParsedWeek {
    let lines = clean_lines(text);
    let mut week = ParsedWeek::new(title);
    if !lines.is_empty() && title.is_empty() {
        week.title = lines[0].clone();
    }
    for line in lines.iter().take(3) {
        if let Some(cap) = WEEK_OF_RE.captures(line) {
            if let Some(month) = month_number(&cap[1]) {
                if let (Ok(year), Ok(day)) = (cap[4].parse::<i32>(), cap[2].parse::<u32>()) {
                    if let Some(d) = NaiveDate::from_ymd_opt(year, month, day) {
                        week.week_of = Some(d);
                    }
                }
            }
            break;
        }
    }
    if week.week_of.is_none() {
        week.week_of = week_start(&week.title, &lines);
    }
    for line in &lines {
        if let Some(cap) = QF_RE.captures(line) {
            week.term = format!("{} {}", &cap[1], &cap[2]);
            break;
        }
    }

    let Some(start) = lines.iter().position(|ln| DAY_RE.is_match(ln)) else {
        week.unparsed = lines;
        return week;
    };
    let body = &lines[start..];
    let chunks = split_days(body, week.week_of);

    for (idx, (day, chunk)) in chunks.iter().enumerate() {
        if chunk.is_empty() {
            continue;
        }
        let text_block = chunk.join(" ");
        let mut due_match: Option<DueMatch> = DUE_RE.captures(&text_block).map(|cap| {
            let whole = cap.get(0).unwrap();
            DueMatch {
                start: whole.start(),
                end: whole.end(),
                token: cap[1].to_lowercase(),
            }
        });
        if due_match.is_none() && DANGLING_DUE_RE.is_match(&text_block) && idx + 1 < chunks.len() {
            if let Some(next_day) = chunks[idx + 1].0 {
                due_match = Some(DueMatch {
                    start: 1_000_000,
                    end: 1_000_000,
                    token: DAYS[next_day.weekday().num_days_from_monday() as usize].to_string(),
                });
            }
        }
        let mut due_text = String::new();
        let mut due: Option<NaiveDate> = None;
        if let Some(dm) = &due_match {
            let token = dm.token.to_lowercase();
            due_text = format!("Due {}", token);
            if token.chars().all(|c| c.is_ascii_digit()) || token.contains('/') {
                if let Some(cap) = DATE_RE.captures(&token) {
                    let month = cap[1].parse::<u32>().unwrap_or(0);
                    let day_num = cap[2].parse::<u32>().unwrap_or(0);
                    let year = day
                        .map(|d| d.year())
                        .unwrap_or_else(|| chrono::Local::now().date_naive().year());
                    due = NaiveDate::from_ymd_opt(year, month, day_num);
                }
            } else if let Some(d) = day {
                due = Some(next_weekday(*d, &token));
            }
        }
        let mut head = text_block.clone();
        let mut detail = String::new();
        if let Some(dm) = &due_match {
            if dm.start < text_block.len() {
                head = text_block[..dm.start].to_string();
            } else {
                head = text_block.clone();
            }
            if dm.end < text_block.len() {
                detail = text_block[dm.end..].to_string();
            }
            head = trim_punct(&head);
            detail = trim_punct(&detail);
        }
        let title_text = guess_title(&head);
        if title_text.is_empty() {
            week.unparsed.push(text_block);
            continue;
        }
        let mut reason = String::new();
        let mut needs_review = false;
        if due.is_none() {
            needs_review = true;
            reason = if due_match.is_none() {
                "no due date in the entry".to_string()
            } else {
                "due date not understood".to_string()
            };
        }
        week.assignments.push(ParsedAssignment {
            title: title_text,
            due,
            due_text,
            day: *day,
            details: detail,
            needs_review,
            reason,
        });
    }
    week
}

pub fn parse_schedules(texts: &[(String, String)]) -> Vec<ParsedWeek> {
    let mut out: Vec<ParsedWeek> = texts
        .iter()
        .map(|(title, body)| parse_week(body, title))
        .collect();
    out.sort_by_key(|w| (w.week_of.is_none(), w.week_of));
    out
}

#[allow(dead_code)]
fn weekday_name(day: Weekday) -> &'static str {
    DAYS[day.num_days_from_monday() as usize]
}
