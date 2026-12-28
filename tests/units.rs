use classroom::attachments::{clean_viewer_text, parse_drive_links};
use classroom::crosscheck::{cross_check, same_work, similarity, Item};
use classroom::watch::{commit, diff, format_new, parse_post};
use serde_json::{json, Map, Value};

const DOC_ID: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz";

#[test]
fn parse_drive_links_recognises_doc_sheet_slide_file_folder() {
    let id = |kind: char| format!("{}{}", kind, "AbCdEfGhIjKlMnOpQrStUvWxYz");
    let links = vec![
        format!("https://docs.google.com/document/d/{}/edit", id('d')),
        format!("https://docs.google.com/spreadsheets/d/{}/edit", id('s')),
        format!("https://docs.google.com/presentation/d/{}/edit", id('p')),
        format!("https://drive.google.com/file/d/{}/view", id('f')),
        format!("https://drive.google.com/drive/folders/{}", id('o')),
        format!("https://drive.google.com/open?id={}", id('n')),
        format!("drive-id:{}", id('x')),
    ];
    let files = parse_drive_links(&links);
    let kinds: Vec<&str> = files.iter().map(|f| f.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec!["doc", "sheet", "slide", "file", "folder", "file", "file"]
    );

    let dup_links = vec![
        format!("drive-id:{}", DOC_ID),
        format!("https://drive.google.com/file/d/{}/view", DOC_ID),
    ];
    assert_eq!(parse_drive_links(&dup_links).len(), 1);
}

#[test]
fn parse_drive_links_ignores_short_or_unrelated_links() {
    let links = vec![
        "https://docs.google.com/document/d/short/edit".to_string(),
        "https://example.com/not-a-drive-link".to_string(),
    ];
    assert!(parse_drive_links(&links).is_empty());
}

#[test]
fn clean_viewer_text_strips_chrome_and_collapses_blanks() {
    let raw = "Move\nFile\n\n\nWeek 13: 11-16-26\n\n\n\nGeometry Honors Schedule S1 Week 13\nPage 1 of 2\nSkip to main content\n\nMonday 11/16  4.3 SSS & SAS\n";
    let cleaned = clean_viewer_text(raw);
    assert_eq!(
        cleaned,
        "Week 13: 11-16-26\n\nGeometry Honors Schedule S1 Week 13\n\nMonday 11/16  4.3 SSS & SAS"
    );
}

#[test]
fn watch_parse_quoted_material() {
    let raw = json!({
        "id": "1",
        "text": "book Material: \"4.3 Notes, HW and KEY\" Created Nov 16 Nov 16 more_vert More options",
        "href": "/c/A/m/1/details"
    });
    let post = parse_post("Geometry Honors", &raw);
    assert_eq!(post.kind, "material");
    assert_eq!(post.title, "4.3 Notes, HW and KEY");
    assert_eq!(post.created, "Nov 16");
    assert_eq!(post.key(), "Geometry Honors::1");
}

#[test]
fn watch_parse_quoted_assignment() {
    let raw = json!({
        "id": "2",
        "text": "assignment Assignment: \"OPTIONAL 2.7-2.9 Section Check\" Created Yesterday more_vert More options",
        "href": ""
    });
    let post = parse_post("Geometry Honors", &raw);
    assert_eq!(post.kind, "assignment");
    assert_eq!(post.title, "OPTIONAL 2.7-2.9 Section Check");
    assert_eq!(post.created, "Yesterday");
}

#[test]
fn watch_parse_announcement_extracts_body() {
    let raw = json!({
        "id": "3",
        "text": "Post by Alex Rivera Created Nov 16 Nov 16 more_vert More options Bring a calculator to class tomorrow.",
        "href": "/c/A/announcements/3"
    });
    let post = parse_post("Geometry Honors", &raw);
    assert_eq!(post.kind, "announcement");
    assert_eq!(post.title, "Bring a calculator to class tomorrow.");
}

#[test]
fn watch_parse_announcement_truncates_long_body() {
    let words = "word ".repeat(40);
    let raw = json!({
        "id": "4",
        "text": format!("Post by Alex Rivera Created Nov 16 more_vert More options {}", words.trim()),
        "href": ""
    });
    let post = parse_post("English 9", &raw);
    assert!(post.title.ends_with('…'));
    assert!(post.title.chars().count() <= 101);
}

#[test]
fn watch_diff_baseline_and_new_items() {
    let raw = json!({"id": "1", "text": "Material: \"One\" Created Nov 16", "href": ""});
    let a = parse_post("Geo", &raw);
    let raw = json!({"id": "2", "text": "Material: \"Two\" Created Nov 17", "href": ""});
    let b = parse_post("Geo", &raw);

    let empty = Map::new();
    let baseline = diff(std::slice::from_ref(&a), &empty, false);
    assert!(baseline.baseline);
    assert_eq!(baseline.new.len(), 1);

    let state = commit(std::slice::from_ref(&a), &empty);
    let second = diff(&[a.clone(), b.clone()], &state, false);
    assert!(!second.baseline);
    assert_eq!(second.new.len(), 1);
    assert_eq!(second.new[0].title, "Two");
    assert_eq!(second.scanned, 2);

    let committed = commit(&[a, b.clone()], &state);
    let keys = committed["seen"].as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert!(committed["last_scan"].as_str().unwrap().len() >= 19);
}

#[test]
fn watch_format_new_is_tsv() {
    let raw = json!({"id": "1", "text": "Material: \"One\" Created Nov 16", "href": "/c/A/m/1"});
    let post = parse_post("Geo", &raw);
    assert_eq!(format_new(&[post]), "material\tGeo\tOne\t/c/A/m/1");
}

#[test]
fn crosscheck_norm_and_similarity() {
    assert_eq!(
        classroom::crosscheck::norm("The 2.7/2.9 Review WS!"),
        "2 7 2 9 review ws"
    );
    assert!(similarity("Persuasive Essay Draft", "Persuasive Essay Draft") > 0.99);
    assert!(similarity("Persuasive Essay Draft", "Unit 3 Summative") < 0.5);
}

#[test]
fn crosscheck_same_work_tokens_and_fuzzy() {
    let a = Item::new("skyward", "2.7/2.9 Review WS", "Geometry Honors");
    let b = Item::new("classroom", "2.7-2.9 Review Worksheet", "Geometry Honors");
    assert!(same_work(&a, &b, 0.62));
    let c = Item::new("classroom", "Biome Poster Project", "Environmental Science");
    assert!(!same_work(&a, &c, 0.62));
}

#[test]
fn crosscheck_splits_both_only_sources() {
    let sky = vec![
        Item::new("skyward", "2.7/2.9 Review Worksheet", "Geometry"),
        Item::new("skyward", "Chapter 5 Reading Notes", "World History"),
    ];
    let cl = vec![
        Item::new("classroom", "2.7-2.9 Review WS", "Geometry"),
        Item::new("classroom", "Density Lab Data Table", "Physical Science"),
    ];
    let result = cross_check(&sky, &cl);
    assert_eq!(result.both.len(), 1);
    assert_eq!(result.both[0].0.title, "2.7/2.9 Review Worksheet");
    assert_eq!(result.only_skyward.len(), 1);
    assert_eq!(result.only_skyward[0].title, "Chapter 5 Reading Notes");
    assert_eq!(result.only_classroom.len(), 1);
    assert_eq!(result.only_classroom[0].title, "Density Lab Data Table");
    let data: Value = result.to_dict();
    assert_eq!(data["both"].as_array().unwrap().len(), 1);
}
