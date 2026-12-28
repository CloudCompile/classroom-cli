use classroom::cdp::Page;
use classroom::identity::{detect, verify, Identity, PROBE_JS};
use classroom::profile::{expected_account, ClassroomError};
use regex::Regex;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Mutex;
use tempfile::TempDir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const SCHOOL: &str = "student@school.example";

struct FakeTab {
    urls: VecDeque<String>,
    active: Vec<String>,
    all: Vec<String>,
    navigated: Vec<String>,
}

impl FakeTab {
    fn new(urls: &[&str], emails: &[&str]) -> Self {
        Self::with_accounts(urls, emails, emails)
    }

    fn with_accounts(urls: &[&str], active: &[&str], all: &[&str]) -> Self {
        Self {
            urls: urls.iter().map(|s| s.to_string()).collect(),
            active: active.iter().map(|s| s.to_string()).collect(),
            all: all.iter().map(|s| s.to_string()).collect(),
            navigated: Vec::new(),
        }
    }
}

impl Page for FakeTab {
    fn url(&mut self) -> Result<String, ClassroomError> {
        Ok(self.urls.front().cloned().unwrap_or_default())
    }

    fn navigate(&mut self, url: &str, _wait_secs: f64) -> Result<(), ClassroomError> {
        self.navigated.push(url.to_string());
        if self.urls.len() > 1 {
            self.urls.pop_front();
        }
        Ok(())
    }

    fn js(&mut self, _expression: &str) -> Result<Value, ClassroomError> {
        let re = Regex::new(r"(?i)[^@\s()<>]+@[^@\s()<>]+\.[a-z]{2,}").unwrap();
        let extract = |items: &[String]| -> Vec<Value> {
            let mut out = Vec::new();
            for item in items {
                for m in re.find_iter(item) {
                    out.push(Value::String(m.as_str().to_lowercase()));
                }
            }
            out
        };
        Ok(serde_json::json!({
            "active": extract(&self.active),
            "all": extract(&self.all),
        }))
    }

    fn wait_for(&mut self, _predicate_js: &str, _timeout: f64) -> bool {
        true
    }
}

fn with_config(content: &str) -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config");
    std::fs::write(&cfg, content).unwrap();
    std::env::set_var("CLASSROOM_CONFIG", &cfg);
    std::env::remove_var("CLASSROOM_ACCOUNT");
    (dir, cfg)
}

#[test]
fn expected_account_from_config() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    assert_eq!(expected_account(), SCHOOL);
}

#[test]
fn env_overrides_config() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    std::env::set_var("CLASSROOM_ACCOUNT", "other@school.example");
    assert_eq!(expected_account(), "other@school.example");
    std::env::remove_var("CLASSROOM_ACCOUNT");
}

#[test]
fn signed_out_detected_by_url() {
    let mut tab = FakeTab::new(&["https://accounts.google.com/v3/signin/identifier"], &[]);
    assert!(matches!(
        detect(&mut tab, 2.5),
        Err(ClassroomError::NotSignedIn(_))
    ));
}

#[test]
fn signed_out_redirect_to_info_page() {
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://www.google.com/account/about/",
        ],
        &[],
    );
    assert!(matches!(
        detect(&mut tab, 2.5),
        Err(ClassroomError::NotSignedIn(_))
    ));
}

#[test]
fn detect_reads_email_from_aria_label() {
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[&format!("Google Account: Test Student\n({})", SCHOOL)],
    );
    let ident = detect(&mut tab, 2.5).unwrap();
    assert_eq!(ident.email, SCHOOL);
}

#[test]
fn verify_accepts_the_school_account() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[SCHOOL],
    );
    assert_eq!(verify(&mut tab, None).unwrap().email, SCHOOL);
}

#[test]
fn verify_rejects_personal_account() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &["someone@gmail.com"],
    );
    match verify(&mut tab, None) {
        Err(ClassroomError::WrongAccount(msg)) => {
            assert!(msg.contains("someone@gmail.com") && msg.contains(SCHOOL));
        }
        other => panic!("expected WrongAccount, got {:?}", other),
    }
}

#[test]
fn verify_rejects_other_school_account() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &["another.student@school.example"],
    );
    assert!(matches!(
        verify(&mut tab, None),
        Err(ClassroomError::WrongAccount(_))
    ));
}

#[test]
fn verify_rejects_when_school_address_is_present_but_not_active() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let mut tab = FakeTab::with_accounts(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &["someone@gmail.com"],
        &["someone@gmail.com", SCHOOL],
    );
    match verify(&mut tab, None) {
        Err(ClassroomError::WrongAccount(msg)) => {
            assert!(msg.contains("someone@gmail.com") && msg.contains(SCHOOL));
        }
        other => panic!("expected WrongAccount, got {:?}", other),
    }
}

#[test]
fn verify_refuses_when_active_account_is_ambiguous() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let mut tab = FakeTab::with_accounts(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[SCHOOL, "someone@gmail.com"],
        &[SCHOOL, "someone@gmail.com"],
    );
    match verify(&mut tab, None) {
        Err(ClassroomError::Other(msg)) => assert!(msg.contains("multiple Google accounts")),
        other => panic!("expected Other error, got {:?}", other),
    }
}

#[test]
fn verify_refuses_when_nothing_is_pinned() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config("# nothing\n");
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[SCHOOL],
    );
    match verify(&mut tab, None) {
        Err(ClassroomError::Other(msg)) => assert!(msg.contains("account=")),
        other => panic!("expected Other error, got {:?}", other),
    }
}

#[test]
fn verify_is_case_insensitive() {
    let _guard = ENV_LOCK.lock().unwrap();
    let (_dir, _) = with_config(&format!("account={}\n", SCHOOL));
    let upper = SCHOOL.to_uppercase();
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[&upper],
    );
    assert_eq!(verify(&mut tab, None).unwrap().email, SCHOOL);
}

#[test]
fn ambiguous_page_with_no_email_errors() {
    let mut tab = FakeTab::new(
        &[
            "https://classroom.google.com/h",
            "https://myaccount.google.com/",
        ],
        &[],
    );
    match detect(&mut tab, 2.5) {
        Err(ClassroomError::Other(msg)) => {
            assert!(msg.contains("could not read the account address"))
        }
        other => panic!("expected Other error, got {:?}", other),
    }
}

#[test]
fn probe_never_clicks() {
    assert!(!PROBE_JS.contains(".click()"));
}

#[test]
fn identity_bool_shape() {
    let ident = Identity {
        email: SCHOOL.to_string(),
        signed_in: true,
    };
    assert!(ident.signed_in);
}
