use chrono::NaiveDate;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

static ARTICLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(the|a|an)\s+").unwrap());
static NON_ALNUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9 ]+").unwrap());
static SPACES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn norm(s: &str) -> String {
    let lowered = s.to_lowercase();
    let stripped = ARTICLE_RE.replace(&lowered, "");
    let cleaned = NON_ALNUM_RE.replace_all(&stripped, " ");
    SPACES_RE.replace_all(&cleaned, " ").trim().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub source: String,
    pub title: String,
    pub course: String,
    pub due: Option<NaiveDate>,
    pub url: String,
    pub detail: String,
}

impl Item {
    pub fn new(
        source: impl Into<String>,
        title: impl Into<String>,
        course: impl Into<String>,
    ) -> Self {
        Self {
            source: source.into(),
            title: title.into(),
            course: course.into(),
            due: None,
            url: String::new(),
            detail: String::new(),
        }
    }

    pub fn norm(&self) -> String {
        norm(&self.title)
    }

    pub fn to_dict(&self) -> Value {
        json!({
            "source": self.source,
            "title": self.title,
            "course": self.course,
            "due": self.due.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "url": self.url,
            "detail": self.detail,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrossCheck {
    pub both: Vec<(Item, Item)>,
    pub only_skyward: Vec<Item>,
    pub only_classroom: Vec<Item>,
}

impl CrossCheck {
    pub fn to_dict(&self) -> Value {
        json!({
            "both": self.both.iter().map(|(a, b)| json!({"skyward": a.to_dict(), "classroom": b.to_dict()})).collect::<Vec<_>>(),
            "only_skyward": self.only_skyward.iter().map(Item::to_dict).collect::<Vec<_>>(),
            "only_classroom": self.only_classroom.iter().map(Item::to_dict).collect::<Vec<_>>(),
        })
    }
}

fn longest_match(
    a: &[char],
    b: &[char],
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut best_i = alo;
    let mut best_j = blo;
    let mut best_size = 0usize;
    for i in alo..ahi {
        for j in blo..bhi {
            let mut k = 0usize;
            while i + k < ahi && j + k < bhi && a[i + k] == b[j + k] {
                k += 1;
            }
            if k > best_size {
                best_size = k;
                best_i = i;
                best_j = j;
            }
        }
    }
    (best_i, best_j, best_size)
}

fn sequence_ratio(a: &str, b: &str) -> f64 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let total = ac.len() + bc.len();
    if total == 0 {
        return 1.0;
    }
    let mut queue = vec![(0usize, ac.len(), 0usize, bc.len())];
    let mut matched = 0usize;
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest_match(&ac, &bc, alo, ahi, blo, bhi);
        if k > 0 {
            matched += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    2.0 * matched as f64 / total as f64
}

pub fn similarity(a: &str, b: &str) -> f64 {
    sequence_ratio(&norm(a), &norm(b))
}

fn tokens(s: &str) -> HashSet<String> {
    let stop: HashSet<&str> = [
        "assignment",
        "worksheet",
        "homework",
        "work",
        "the",
        "and",
        "due",
        "for",
    ]
    .into_iter()
    .collect();
    norm(s)
        .split_whitespace()
        .filter(|t| t.chars().count() > 2 && !stop.contains(t))
        .map(str::to_string)
        .collect()
}

pub fn same_work(a: &Item, b: &Item, threshold: f64) -> bool {
    let ta = tokens(&a.title);
    let tb = tokens(&b.title);
    if !ta.is_empty() && !tb.is_empty() {
        let overlap = ta.intersection(&tb).count() as f64 / ta.len().min(tb.len()).max(1) as f64;
        if overlap >= 0.6 {
            return true;
        }
    }
    similarity(&a.title, &b.title) >= threshold
}

fn sort_items(items: &mut [Item]) {
    items.sort_by(|a, b| {
        (a.due.is_none(), a.due, a.title.to_lowercase()).cmp(&(
            b.due.is_none(),
            b.due,
            b.title.to_lowercase(),
        ))
    });
}

pub fn cross_check(skyward: &[Item], classroom: &[Item]) -> CrossCheck {
    let mut matched_cl: HashSet<usize> = HashSet::new();
    let mut out = CrossCheck::default();
    for a in skyward {
        let mut hit: Option<usize> = None;
        for (i, b) in classroom.iter().enumerate() {
            if matched_cl.contains(&i) {
                continue;
            }
            if same_work(a, b, 0.62) {
                hit = Some(i);
                break;
            }
        }
        match hit {
            None => out.only_skyward.push(a.clone()),
            Some(i) => {
                matched_cl.insert(i);
                out.both.push((a.clone(), classroom[i].clone()));
            }
        }
    }
    out.only_classroom = classroom
        .iter()
        .enumerate()
        .filter(|(i, _)| !matched_cl.contains(i))
        .map(|(_, b)| b.clone())
        .collect();
    sort_items(&mut out.only_skyward);
    sort_items(&mut out.only_classroom);
    out
}
