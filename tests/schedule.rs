use chrono::NaiveDate;
use classroom::schedule::{parse_schedules, parse_week, ParsedWeek};
use std::path::PathBuf;

fn fixture_weeks() -> Vec<ParsedWeek> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/schedules.json");
    let text = std::fs::read_to_string(path).unwrap();
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
    let texts: Vec<(String, String)> = map
        .into_iter()
        .map(|(k, v)| (k, v.as_str().unwrap().to_string()))
        .collect();
    parse_schedules(&texts)
}

fn by_title<'a>(weeks: &'a [ParsedWeek], frag: &str) -> &'a ParsedWeek {
    weeks.iter().find(|w| w.title.contains(frag)).unwrap()
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn week13_header() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 13");
    assert_eq!(w.week_of, Some(date(2026, 11, 16)));
    assert_eq!(w.term, "1st Semester");
}

#[test]
fn week13_every_class_day_has_a_due_date() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 13");
    let dated: Vec<_> = w.assignments.iter().filter(|a| !a.needs_review).collect();
    assert_eq!(dated.len(), 4);
    let dues: Vec<_> = dated.iter().map(|a| a.due).collect();
    assert_eq!(
        dues,
        vec![
            Some(date(2026, 11, 17)),
            Some(date(2026, 11, 18)),
            Some(date(2026, 11, 19)),
            Some(date(2026, 11, 20))
        ]
    );
}

#[test]
fn week13_titles_are_just_the_assignment() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 13");
    let titles: Vec<&str> = w.assignments.iter().map(|a| a.title.as_str()).collect();
    assert!(titles.contains(&"4.3 SSS & SAS"));
    assert!(!titles.iter().any(|t| t.contains("pg.305")));
}

#[test]
fn week13_flags_the_no_homework_day() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 13");
    let flagged: Vec<_> = w.assignments.iter().filter(|a| a.needs_review).collect();
    assert_eq!(flagged.len(), 1);
    assert!(flagged[0].title.contains("Check for Learning"));
    assert!(flagged[0].reason.contains("no due date"));
}

#[test]
fn week4_due_colon_form() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 4");
    let a = w
        .assignments
        .iter()
        .find(|x| x.title.starts_with("1.4 Angle"))
        .unwrap();
    assert_eq!(a.due, Some(date(2026, 9, 18)));
    assert_eq!(a.due_text.to_lowercase(), "due friday");
}

#[test]
fn week4_due_wraps_to_next_week() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 4");
    let a = w
        .assignments
        .iter()
        .find(|x| x.title.starts_with("1.5 Angle"))
        .unwrap();
    assert_eq!(a.due, Some(date(2026, 9, 22)));
}

#[test]
fn week4_borrowed_weekday_for_wrapped_due() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 4");
    let a = w
        .assignments
        .iter()
        .find(|x| x.title.starts_with("1.1-1.3 Review"))
        .unwrap();
    assert_eq!(a.due, Some(date(2026, 9, 16)));
}

#[test]
fn week4_in_class_work_is_flagged_not_invented() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 4");
    let flagged: Vec<&str> = w
        .assignments
        .iter()
        .filter(|a| a.needs_review)
        .map(|a| a.title.as_str())
        .collect();
    assert!(flagged.iter().any(|t| t.contains("Assessment")));
    assert!(w
        .assignments
        .iter()
        .filter(|a| a.needs_review)
        .all(|a| a.due.is_none()));
}

#[test]
fn week6_only_the_real_deadline_is_dated() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 6");
    let dated: Vec<_> = w.assignments.iter().filter(|a| !a.needs_review).collect();
    assert_eq!(dated.len(), 1);
    assert_eq!(dated[0].due, Some(date(2026, 10, 5)));
    assert!(dated[0].title.contains("Final Draft"));
}

#[test]
fn week6_reproduces_the_source_typo() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 6");
    let days: Vec<_> = w.assignments.iter().map(|a| a.day).collect();
    assert!(days.contains(&Some(date(2026, 10, 30))));
}

#[test]
fn week6_no_invented_dates() {
    let weeks = fixture_weeks();
    let w = by_title(&weeks, "Week 6");
    assert_eq!(w.assignments.iter().filter(|a| a.due.is_some()).count(), 1);
}

#[test]
fn all_weeks_parse_and_are_ordered() {
    let weeks = fixture_weeks();
    assert_eq!(weeks.len(), 3);
    let week_ofs: Vec<_> = weeks.iter().map(|w| w.week_of).collect();
    assert_eq!(
        week_ofs,
        vec![
            Some(date(2026, 9, 14)),
            Some(date(2026, 9, 28)),
            Some(date(2026, 11, 16))
        ]
    );
}

#[test]
fn due_always_after_the_listed_day() {
    for w in fixture_weeks() {
        for a in w.assignments {
            if let (Some(due), Some(day)) = (a.due, a.day) {
                assert!(due >= day, "{}: due {} before day {}", a.title, due, day);
            }
        }
    }
}

#[test]
fn every_entry_is_either_dated_or_flagged() {
    for w in fixture_weeks() {
        for a in w.assignments {
            assert!(a.due.is_some() || a.needs_review, "{}", a.title);
        }
    }
}

#[test]
fn serialises() {
    let weeks = fixture_weeks();
    let data = weeks[0].to_dict();
    let obj = data.as_object().unwrap();
    let keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 5);
    for key in ["title", "week_of", "term", "assignments", "unparsed"] {
        assert!(keys.contains(&key), "missing key {key}");
    }
    assert!(serde_json::to_string(&data).is_ok());
}

#[test]
fn empty_and_headerless_documents() {
    assert!(parse_week("", "").assignments.is_empty());
    let w = parse_week("Some random note\nwith no days", "");
    assert!(w.assignments.is_empty());
    assert!(!w.unparsed.is_empty());
}

#[test]
fn week_of_title_fallback() {
    let w = parse_week("Monday\n11/16\nThing Due Tuesday:", "Week 13: 11-16-26");
    assert_eq!(w.week_of, Some(date(2026, 11, 16)));
    assert_eq!(w.assignments[0].due, Some(date(2026, 11, 17)));
}
