use crate::attachments::{self, DriveFile};
use crate::cdp::{self, Page, Tab};
use crate::identity::{self, Identity};
use crate::profile::{self, Browser, ClassroomError, SIGNIN_URL};
use crate::scrape::{self, Assignment, ClassworkItem, Course};
use crate::watch::{self, Post};
use serde_json::Value;
use std::io::Write;
use std::time::Duration;

pub trait Backend {
    fn open(&mut self, err: &mut dyn Write) -> Result<(), i32>;
    fn email(&self) -> String;
    fn allowed(&self) -> String;
    fn profile_dir(&self) -> String;
    fn reset_profile(&mut self);
    fn courses(&mut self) -> Result<Vec<Course>, ClassroomError>;
    fn todo(&mut self) -> Result<Vec<Assignment>, ClassroomError>;
    fn missing(&mut self) -> Result<Vec<Assignment>, ClassroomError>;
    fn done(&mut self) -> Result<Vec<Assignment>, ClassroomError>;
    fn classwork(&mut self, course: &Course) -> Result<Vec<ClassworkItem>, ClassroomError>;
    fn detail(&mut self, item: Assignment) -> Result<Assignment, ClassroomError>;
    fn open_classwork_item(
        &mut self,
        course: &Course,
        match_: &str,
    ) -> Result<Vec<DriveFile>, ClassroomError>;
    fn read_drive_file(
        &mut self,
        file_id: &str,
        kind: &str,
    ) -> Result<(String, String), ClassroomError>;
    fn schedule_texts(
        &mut self,
        course: &Course,
        match_: &str,
        weeks: usize,
    ) -> Result<Vec<(String, String)>, ClassroomError>;
    fn scan_posts(&mut self, courses: &[Course]) -> Vec<Post>;
}

pub fn gate_identity(
    page: &mut dyn Page,
    allowed: Option<&str>,
    err: &mut dyn Write,
) -> Result<Identity, i32> {
    match identity::verify(page, allowed) {
        Ok(ident) => Ok(ident),
        Err(ClassroomError::NotSignedIn(e)) => {
            let _ = writeln!(err, "not signed in: {}\nrun classroom login", e);
            Err(2)
        }
        Err(ClassroomError::WrongAccount(e)) => {
            let _ = writeln!(err, "refusing to continue: {}", e);
            Err(4)
        }
        Err(e) => {
            let _ = writeln!(err, "classroom error: {}", e);
            Err(3)
        }
    }
}

pub struct LiveBackend {
    #[allow(dead_code)]
    browser: Option<Browser>,
    tab: Option<Tab>,
    email: String,
    quiet: bool,
}

impl Default for LiveBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveBackend {
    pub fn new() -> Self {
        Self {
            browser: None,
            tab: None,
            email: String::new(),
            quiet: false,
        }
    }

    fn tab(&mut self) -> &mut Tab {
        self.tab.as_mut().expect("backend opened before use")
    }
}

impl Backend for LiveBackend {
    fn open(&mut self, err: &mut dyn Write) -> Result<(), i32> {
        if self.tab.is_some() {
            return Ok(());
        }
        let port = profile::cdp_port();
        let mut browser = Browser::new(port);
        if browser.json("/json/version").is_err() {
            match profile::launch(false, None, SIGNIN_URL, 8.0) {
                Ok(launched) => browser = launched,
                Err(e) => {
                    let _ = writeln!(
                        err,
                        "{}\nIf you haven't signed in yet, run:\n  classroom login",
                        e
                    );
                    return Err(3);
                }
            }
        }
        let mut tab = match cdp::work_tab(&browser, cdp::WORK_TAB_URL, 3.0) {
            Ok(t) => t,
            Err(e) => {
                let _ = writeln!(err, "classroom error: {}", e);
                return Err(3);
            }
        };
        let ident = gate_identity(&mut tab, None, err)?;
        if !self.quiet {
            let _ = writeln!(err, "reading as {}", ident.email);
        }
        self.email = ident.email;
        self.browser = Some(browser);
        self.tab = Some(tab);
        Ok(())
    }

    fn email(&self) -> String {
        self.email.clone()
    }

    fn allowed(&self) -> String {
        profile::expected_account()
    }

    fn profile_dir(&self) -> String {
        profile::profile_dir().display().to_string()
    }

    fn reset_profile(&mut self) {
        profile::reset_profile();
    }

    fn courses(&mut self) -> Result<Vec<Course>, ClassroomError> {
        scrape::courses(self.tab())
    }

    fn todo(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        scrape::todo(self.tab())
    }

    fn missing(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        scrape::missing(self.tab())
    }

    fn done(&mut self) -> Result<Vec<Assignment>, ClassroomError> {
        scrape::done(self.tab())
    }

    fn classwork(&mut self, course: &Course) -> Result<Vec<ClassworkItem>, ClassroomError> {
        scrape::classwork(self.tab(), course)
    }

    fn detail(&mut self, item: Assignment) -> Result<Assignment, ClassroomError> {
        scrape::detail(self.tab(), item)
    }

    fn open_classwork_item(
        &mut self,
        course: &Course,
        match_: &str,
    ) -> Result<Vec<DriveFile>, ClassroomError> {
        attachments::open_classwork_item(self.tab(), course, match_)
    }

    fn read_drive_file(
        &mut self,
        file_id: &str,
        kind: &str,
    ) -> Result<(String, String), ClassroomError> {
        attachments::read_drive_file(self.tab(), file_id, kind)
    }

    fn schedule_texts(
        &mut self,
        course: &Course,
        match_: &str,
        weeks: usize,
    ) -> Result<Vec<(String, String)>, ClassroomError> {
        let tab = self.tab();
        let cid = attachments::cid_for(course);
        let url = format!("{}/w/{}/t/all", scrape::BASE, cid);
        let rows = attachments::classwork_rows_for_course(tab, course)?;
        let needle = match_.trim().to_lowercase();
        let hits: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        let mut texts: Vec<(String, String)> = Vec::new();
        for &i in hits.iter().take(weeks.max(1)) {
            tab.navigate(&url, 2.5)?;
            let _ = tab.js(&attachments::js_click_row(i))?;
            std::thread::sleep(Duration::from_secs(2));
            let links_value = tab.js(attachments::JS_DRIVE_LINKS)?;
            let links: Vec<String> = links_value
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .filter(|l| l.contains("/d/"))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let files = attachments::parse_drive_links(&links);
            let Some(first) = files.first() else {
                continue;
            };
            let (title, body) = attachments::read_drive_file(tab, &first.file_id, &first.kind)?;
            let key = if title.is_empty() {
                match_.to_string()
            } else {
                title
            };
            if let Some(existing) = texts.iter_mut().find(|(k, _)| k == &key) {
                existing.1 = body;
            } else {
                texts.push((key, body));
            }
        }
        Ok(texts)
    }

    fn scan_posts(&mut self, courses: &[Course]) -> Vec<Post> {
        watch::scan(self.tab(), courses)
    }
}
