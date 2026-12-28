use clap::{CommandFactory, Parser};
use classroom::attachments;
use classroom::backend::{gate_identity, Backend};
use classroom::cdp::Page;
use classroom::cli::{run_cli, Cli};
use classroom::profile::ClassroomError;
use classroom::scrape::{Assignment, ClassworkItem, Course};
use classroom::watch::Post;
use regex::Regex;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Write;
use std::sync::Mutex;
use tempfile::TempDir;

const SCHOOL: &str = "student@school.example";

fn course(name: &str, href: &str, section: &str, teacher: &str) -> Course {
    Course {
        name: name.to_string(),
        href: href.to_string(),
        course_id: String::new(),
        section: section.to_string(),
        teacher: teacher.to_string(),
        next: String::new(),
    }
}

#[derive(Default)]
struct MockBackend {
    open_err: Option<i32>,
    opened: bool,
    courses: Vec<Course>,
    todo: Vec<Assignment>,
    missing: Vec<Assignment>,
    done: Vec<Assignment>,
    classwork_items: Vec<ClassworkItem>,
    detail_calls: Vec<String>,
    scan_posts: Vec<Post>,
    schedule_calls: Vec<(String, String)>,
    reset_called: bool,
    email: String,
    allowed: String,
}

impl MockBackend {
    fn new() -> Self {
        Self {
            email: SCHOOL.to_string(),
            allowed: SCHOOL.to_string(),
            ..Default::default()
        }
    }
}

impl Backend for MockBackend {
    fn open(&mut self, _err: &mut dyn Write) -> Result<(), i32> {
        if let Some(code) = self.open_err {
            return Err(code);
        }
        self.opened = true;
        Ok(())
    }
    fn email(&self) -> String {
        self.email.clone()
    }
    fn allowed(&self) -> String {
        self.allowed.clone()
    }
    fn profile_dir(&self) -> String {
        "/tmp/profile".to_string()
    }
    fn reset_profile(&mut self) {
        self.reset_called = true;
    }
    fn courses(&mut self) -> Result<Vec<Course>, ClassroomError> {
        Ok(self.courses.clone())
    }
    fn todo(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        Ok(self.todo.clone())
    }
    fn missing(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        Ok(self.missing.clone())
    }
    fn done(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        Ok(self.done.clone())
    }
    fn classwork(&mut self, _course: &Course) -> Result<Vec<ClassworkItem>, ClassroomError> {
        Ok(self.classwork_items.clone())
    }
    fn detail(&mut self, item: Assignment) -> Result<Assignment, ClassroomError> {
        self.detail_calls.push(item.title.clone());
        Ok(item)
    }
    fn open_classwork_item(
        &mut self,
        _course: &Course,
        _match: &str,
    ) -> Result<Vec<classroom::attachments::DriveFile>, ClassroomError> {
        Ok(Vec::new())
    }
    fn read_drive_file(
        &mut self,
        _file_id: &str,
        _kind: &str,
    ) -> Result<(String, String), ClassroomError> {
        Ok((String::new(), String::new()))
    }
    fn schedule_texts(
        &mut self,
        course: &Course,
        match_: &str,
        _weeks: usize,
    ) -> Result<Vec<(String, String)>, ClassroomError> {
        self.schedule_calls
            .push((course.name.clone(), match_.to_string()));
        Ok(Vec::new())
    }
    fn scan_posts(&mut self, _courses: &[Course]) -> Vec<Post> {
        self.scan_posts.clone()
    }
}

fn run(args: &[&str], backend: &mut MockBackend) -> (i32, String, String) {
    let cli = Cli::try_parse_from(std::iter::once("classroom").chain(args.iter().copied()))
        .expect("parse cli args");
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    let code = run_cli(cli, backend, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn school_courses() -> Vec<Course> {
    vec![
        course("Geometry Honors", "/c/AAAA", "3rd Hour", "Rivera, Alex"),
        course("World History", "/c/BBBB", "2", "Ortiz, Sam"),
    ]
}

#[test]
fn help_lists_commands() {
    let cmd = Cli::command();
    let names: Vec<String> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_string())
        .collect();
    for expected in [
        "login",
        "whoami",
        "courses",
        "todo",
        "missing",
        "done",
        "classwork",
        "show",
        "attachments",
        "read",
        "parse",
        "watch",
        "sync",
        "crosscheck",
        "logout",
    ] {
        assert!(names.contains(&expected.to_string()), "missing {expected}");
    }
}

#[test]
fn courses() {
    let mut b = MockBackend::new();
    b.courses = school_courses();
    let (code, out, _err) = run(&["courses"], &mut b);
    assert_eq!(code, 0);
    assert!(out.contains("Geometry Honors"));
    assert!(out.contains("Rivera, Alex"));
}

#[test]
fn courses_json() {
    let mut b = MockBackend::new();
    b.courses = school_courses();
    let (code, out, _err) = run(&["courses", "--json"], &mut b);
    assert_eq!(code, 0);
    let data: Value = serde_json::from_str(&out).unwrap();
    let names: Vec<&str> = data["courses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Geometry Honors", "World History"]);
}

#[test]
fn missing() {
    let mut b = MockBackend::new();
    b.missing = vec![
        Assignment::new("Essay", "English", "/c/A/a/1/details"),
        Assignment::new("Old lab", "Biology", "/c/B/a/2/details"),
    ];
    let (code, out, _err) = run(&["missing"], &mut b);
    assert_eq!(code, 0);
    assert!(out.contains("Essay") && out.contains("2 items"));
}

#[test]
fn missing_detail_calls_scrape() {
    let mut b = MockBackend::new();
    b.missing = vec![Assignment::new("Essay", "English", "/c/A/a/1/details")];
    let (code, _out, _err) = run(&["missing", "--detail"], &mut b);
    assert_eq!(code, 0);
    assert_eq!(b.detail_calls, vec!["Essay".to_string()]);
}

#[test]
fn classwork_requires_course() {
    let mut b = MockBackend::new();
    b.courses = school_courses();
    let (code, _out, err) = run(&["classwork"], &mut b);
    assert_eq!(code, 1);
    assert!(err.contains("--course is required"));
    assert!(err.contains("Geometry Honors"));
}

#[test]
fn classwork_unknown_course() {
    let mut b = MockBackend::new();
    b.courses = school_courses();
    let (code, _out, err) = run(&["classwork", "-c", "Astronomy"], &mut b);
    assert_eq!(code, 1);
    assert!(err.contains("no course matching"));
}

#[test]
fn classwork_renders() {
    let mut b = MockBackend::new();
    b.courses = school_courses();
    b.classwork_items = vec![ClassworkItem {
        title: "4.3 Notes".into(),
        kind: "material".into(),
        dates: "Posted Nov 16".into(),
        icon: "book".into(),
    }];
    let (code, out, _err) = run(&["classwork", "-c", "geom"], &mut b);
    assert_eq!(code, 0);
    assert!(out.contains("4.3 Notes") && out.contains("Material"));
}

#[test]
fn show_no_match() {
    let mut b = MockBackend::new();
    let (code, _out, err) = run(&["show", "-t", "nothing"], &mut b);
    assert_eq!(code, 1);
    assert!(err.contains("no matching assignment"));
}

#[test]
fn show_pick_out_of_range() {
    let mut b = MockBackend::new();
    b.todo = vec![Assignment::new("Essay", "English", "/c/A/a/1/details")];
    let (code, _out, err) = run(&["show", "-t", "essay", "--pick", "5"], &mut b);
    assert_eq!(code, 1);
    assert!(err.contains("out of range"));
}

#[test]
fn logout_requires_reset_flag() {
    let mut b = MockBackend::new();
    let (code, _out, err) = run(&["logout"], &mut b);
    assert_eq!(code, 1);
    assert!(err.contains("--reset"));
}

#[test]
fn logout_reset() {
    let mut b = MockBackend::new();
    let (code, out, _err) = run(&["logout", "--reset"], &mut b);
    assert_eq!(code, 0);
    assert!(b.reset_called);
    assert!(out.contains("classroom profile deleted"));
}

struct GatePage {
    urls: VecDeque<String>,
    emails: Vec<String>,
}

impl GatePage {
    fn new(urls: &[&str], emails: &[&str]) -> Self {
        Self {
            urls: urls.iter().map(|s| s.to_string()).collect(),
            emails: emails.iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl Page for GatePage {
    fn url(&mut self) -> Result<String, ClassroomError> {
        Ok(self.urls.front().cloned().unwrap_or_default())
    }
    fn navigate(&mut self, _url: &str, _wait_secs: f64) -> Result<(), ClassroomError> {
        if self.urls.len() > 1 {
            self.urls.pop_front();
        }
        Ok(())
    }
    fn js(&mut self, _expression: &str) -> Result<Value, ClassroomError> {
        let re = Regex::new(r"(?i)[^@\s()<>]+@[^@\s()<>]+\.[a-z]{2,}").unwrap();
        let mut out = Vec::new();
        for item in &self.emails {
            for m in re.find_iter(item) {
                out.push(Value::String(m.as_str().to_lowercase()));
            }
        }
        Ok(serde_json::json!({"active": out.clone(), "all": out}))
    }
    fn wait_for(&mut self, _predicate_js: &str, _timeout: f64) -> bool {
        true
    }
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn config_env() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config");
    std::fs::write(&cfg, format!("account={}\n", SCHOOL)).unwrap();
    std::env::set_var("CLASSROOM_CONFIG", &cfg);
    std::env::remove_var("CLASSROOM_ACCOUNT");
    (dir, cfg)
}

#[test]
fn open_refuses_wrong_account() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = config_env();
    let mut page = GatePage::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &["me@gmail.com"],
    );
    let mut err: Vec<u8> = Vec::new();
    let code = gate_identity(&mut page, None, &mut err).unwrap_err();
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 4, "wrong account must be a hard stop");
    assert!(err.contains("refusing to continue"));
    assert!(err.contains("me@gmail.com"));
}

#[test]
fn open_handles_signed_out() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = config_env();
    let mut page = GatePage::new(&["https://accounts.google.com/v3/signin/identifier"], &[]);
    let mut err: Vec<u8> = Vec::new();
    let code = gate_identity(&mut page, None, &mut err).unwrap_err();
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 2);
    assert!(err.contains("not signed in"));
    assert!(err.contains("classroom login"));
}

#[test]
fn open_proceeds_when_identity_ok() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = config_env();
    let mut page = GatePage::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[SCHOOL],
    );
    let mut err: Vec<u8> = Vec::new();
    let ident = gate_identity(&mut page, None, &mut err).unwrap();
    assert_eq!(ident.email, SCHOOL);
    let mut b = MockBackend::new();
    b.courses = school_courses();
    let (code, out, _err) = run(&["courses"], &mut b);
    assert_eq!(code, 0);
    assert!(out.contains("Geometry Honors"));
}

struct NavPage {
    navigations: Vec<String>,
}

impl Page for NavPage {
    fn url(&mut self) -> Result<String, ClassroomError> {
        Ok(String::new())
    }
    fn navigate(&mut self, url: &str, _wait_secs: f64) -> Result<(), ClassroomError> {
        self.navigations.push(url.to_string());
        Ok(())
    }
    fn js(&mut self, _expression: &str) -> Result<Value, ClassroomError> {
        Ok(Value::Array(Vec::new()))
    }
    fn wait_for(&mut self, _predicate_js: &str, _timeout: f64) -> bool {
        true
    }
}

#[test]
fn parse_reads_rows_after_course_lookup() {
    let mut page = NavPage {
        navigations: Vec::new(),
    };
    let target = course("Geo", "/c/AA", "", "");
    let rows = attachments::classwork_rows_for_course(&mut page, &target).unwrap();
    assert!(rows.is_empty());
    assert!(
        page.navigations.iter().any(|u| u.contains("/w/AA/t/all")),
        "must navigate to the classwork page before reading rows"
    );
    let mut b = MockBackend::new();
    b.courses = vec![course("Geo", "/c/AA", "", "")];
    let (code, out, _err) = run(&["parse", "-c", "geo", "-m", "Week", "--json"], &mut b);
    assert_eq!(code, 0);
    assert_eq!(
        b.schedule_calls,
        vec![("Geo".to_string(), "Week".to_string())]
    );
    let data: Value = serde_json::from_str(&out).unwrap();
    assert!(data["weeks"].as_array().unwrap().is_empty());
}

#[test]
fn parse_local_file_without_browser() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("schedule.txt");
    std::fs::write(
        &path,
        "Week of November 16, 2026\n1st Semester\nMonday\n11/16\nThing Due Tuesday:\n",
    )
    .unwrap();
    let mut b = MockBackend::new();
    let (code, out, _err) = run(
        &["parse", "--file", path.to_str().unwrap(), "--json"],
        &mut b,
    );
    assert_eq!(code, 0);
    assert!(!b.opened, "local file parse must not open a browser");
    let data: Value = serde_json::from_str(&out).unwrap();
    let weeks = data["weeks"].as_array().unwrap();
    assert_eq!(weeks.len(), 1);
    assert_eq!(weeks[0]["assignments"][0]["due"], "2026-11-17");
}

#[test]
fn whoami_prints_profile_and_pin() {
    let mut b = MockBackend::new();
    let (code, out, err) = run(&["whoami"], &mut b);
    assert_eq!(code, 0);
    assert!(out.contains(SCHOOL));
    assert!(out.contains("profile: /tmp/profile"));
    assert!(out.contains("pinned to: student@school.example"));
    assert!(!err.contains("reading as"));
}
