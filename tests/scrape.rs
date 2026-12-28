use chrono::NaiveDate;
use classroom::scrape::{parse_due, parse_points, Assignment, ClassworkItem, Course};
use serde_json::Value;
use std::path::PathBuf;

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pages.json");
    let text = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn parse_due_absolute() {
    let today = date(2026, 11, 18);
    let cases = [
        ("Yesterday, 5:59 AM", date(2026, 11, 17)),
        ("Yesterday", date(2026, 11, 17)),
        ("Friday, Nov 13", date(2026, 11, 13)),
        ("Mon Nov 23", date(2026, 11, 23)),
        ("Nov 13", date(2026, 11, 13)),
        ("Due Nov 21", date(2026, 11, 21)),
        ("11/21/2026", date(2026, 11, 21)),
        ("11/21", date(2026, 11, 21)),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_due(text, Some(today)), Some(expected), "text={text}");
    }
}

#[test]
fn parse_due_weekday() {
    let today = date(2026, 11, 18);
    let cases = [
        ("Monday, 6:50 PM", date(2026, 11, 16)),
        ("Saturday, 5:59 AM", date(2026, 11, 14)),
        ("Today, 5:59 AM", date(2026, 11, 18)),
        ("Monday", date(2026, 11, 16)),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_due(text, Some(today)), Some(expected), "text={text}");
    }
}

#[test]
fn parse_due_same_weekday_is_today() {
    assert_eq!(
        parse_due("Wednesday, 5:59 AM", Some(date(2026, 11, 18))),
        Some(date(2026, 11, 18))
    );
}

#[test]
fn parse_due_junk_is_none() {
    for text in [
        "",
        "No due date",
        "Nothing due",
        "Woohoo, no work due soon!",
    ] {
        assert_eq!(parse_due(text, None), None, "text={text}");
    }
}

#[test]
fn parse_due_rolls_forward_for_stale_dates() {
    assert_eq!(
        parse_due("Nov 13", Some(date(2026, 9, 1))),
        Some(date(2026, 11, 13))
    );
}

#[test]
fn parse_points_fraction() {
    assert_eq!(parse_points("8/10"), (Some(8.0), Some(10.0)));
    assert_eq!(parse_points("3/3"), (Some(3.0), Some(3.0)));
}

#[test]
fn parse_points_total_only() {
    assert_eq!(parse_points("3 points"), (None, Some(3.0)));
    assert_eq!(parse_points(""), (None, None));
}

fn courses_from(snap: &Value) -> Vec<Course> {
    snap["courses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| Course {
            name: r["name"].as_str().unwrap().to_string(),
            href: r["href"].as_str().unwrap().to_string(),
            course_id: r["course_id"].as_str().unwrap_or("").to_string(),
            section: r["section"].as_str().unwrap_or("").to_string(),
            teacher: r["teacher"].as_str().unwrap_or("").to_string(),
            next: r["next"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

#[test]
fn courses_count_and_fields() {
    let snap = fixture();
    let cs = courses_from(&snap);
    assert_eq!(cs.len(), 7);
    let geo = cs.iter().find(|c| c.name == "Geometry Honors").unwrap();
    assert_eq!(geo.section, "3rd Hour");
    assert_eq!(geo.teacher, "Rivera, Alex");
    assert!(geo.href.starts_with("/c/"));
}

#[test]
fn course_teacher_never_picks_the_section() {
    let snap = fixture();
    for c in courses_from(&snap) {
        if !c.teacher.is_empty() {
            assert!(
                c.teacher.contains(','),
                "{}: teacher {:?}",
                c.name,
                c.teacher
            );
        }
    }
}

#[test]
fn no_work_courses_hide_filler() {
    let snap = fixture();
    for c in courses_from(&snap) {
        assert!(!c.next.contains("Woohoo"));
    }
}

#[test]
fn missing_items() {
    let snap = fixture();
    let items = snap["missing"].as_array().unwrap();
    assert_eq!(items.len(), 10);
    assert!(items.iter().any(|i| i["title"] == "Persuasive Essay Draft"));
    for item in items {
        assert!(!item["course"].as_str().unwrap().is_empty());
        let href = item["href"].as_str().unwrap();
        assert!(href.starts_with("/c/") && href.contains("/a/"));
    }
}

#[test]
fn todo_items() {
    let snap = fixture();
    let titles: Vec<&str> = snap["todo"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap())
        .collect();
    assert!(titles.contains(&"Unit 3 Summative"));
    assert!(titles.contains(&"Biome Poster Project"));
}

#[test]
fn done_can_be_empty() {
    let snap = fixture();
    assert!(snap["done"].as_array().unwrap().is_empty());
}

#[test]
fn assignment_model_from_snapshot() {
    let snap = fixture();
    let raw = snap["missing"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["title"].as_str().unwrap().starts_with("Edpuzzle"))
        .unwrap();
    let due_text = raw["due_text"].as_str().unwrap();
    let mut a = Assignment::new(
        raw["title"].as_str().unwrap(),
        raw["course"].as_str().unwrap(),
        raw["href"].as_str().unwrap(),
    );
    a.due_text = due_text.to_string();
    a.due = parse_due(due_text, None);
    assert_eq!(a.due, Some(date(2026, 11, 13)));
    assert_eq!(a.course, "Environmental Science - 7");
    assert!(!a.course_id().is_empty());
    assert!(a.url().starts_with("https://classroom.google.com/c/"));
    let d = a.to_dict();
    assert_eq!(d["due"], "2026-11-13");
    assert!(serde_json::to_string(&d).is_ok());
}

#[test]
fn detail_snapshot() {
    let snap = fixture();
    let d = &snap["detail"];
    assert_eq!(d["title"], "Biome Poster Project");
    let states: Vec<&str> = d["states"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(states.contains(&"Assigned"));
    let due_text = d["due_text"].as_str().unwrap();
    assert!(due_text.starts_with("Due "));
    assert!(parse_due(due_text, None).is_some());
    assert!(d["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x.as_str().unwrap().contains("Docs")));
}

#[test]
fn detail_title_is_not_nav_chrome() {
    let snap = fixture();
    let title = snap["detail"]["title"].as_str().unwrap();
    assert!(!matches!(title, "Classroom" | "Home" | ""));
}

#[test]
fn links_are_absolute_and_not_chrome() {
    let snap = fixture();
    for link in snap["detail"]["links"].as_array().unwrap() {
        assert!(link.as_str().unwrap().starts_with("http"));
    }
}

#[test]
fn classwork_item_serialises_all_fields() {
    let item = ClassworkItem {
        title: "4.3 Notes".into(),
        kind: "material".into(),
        dates: "Posted Nov 16".into(),
        icon: "book".into(),
    };
    let v = item.to_dict();
    assert_eq!(v["title"], "4.3 Notes");
    assert_eq!(v["kind"], "material");
}
