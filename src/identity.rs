use crate::cdp::Page;
use crate::profile::{expected_account, ClassroomError, ACCOUNTS_URL};
use std::collections::BTreeSet;

pub const PROBE_JS: &str = r#"
(() => {
  const extract = s => {
    const out = [];
    if (!s) return out;
    for (const m of String(s).matchAll(/[^@\s()<>]+@[^@\s()<>]+\.[a-z]{2,}/gi)) {
      out.push(m[0].toLowerCase());
    }
    return out;
  };
  const active = new Set();
  const all = new Set();
  const add = (set, s) => {
    for (const e of extract(s)) set.add(e);
  };
  // The signed-in account is exposed on the avatar / account chooser button.
  // Read-only: clicking it would trigger a client-side navigation
  // mid-evaluation.
  for (const el of document.querySelectorAll('[aria-label*="Google Account"], [aria-label*="Google account"], [data-email]')) {
    add(active, el.getAttribute('aria-label'));
    add(active, el.getAttribute('data-email'));
    add(all, el.getAttribute('aria-label'));
    add(all, el.getAttribute('data-email'));
  }
  for (const el of document.querySelectorAll('[aria-label], [title]')) {
    add(all, el.getAttribute('aria-label'));
    add(all, el.getAttribute('title'));
  }
  for (const el of document.querySelectorAll('span, div, a')) {
    if (el.children.length === 0) add(all, el.textContent);
  }
  return { active: [...active], all: [...all] };
})()
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub email: String,
    pub signed_in: bool,
}

pub fn detect(page: &mut dyn Page, settle: f64) -> Result<Identity, ClassroomError> {
    let url = page.url().unwrap_or_default();
    if url.contains("accounts.google.com") {
        return Err(ClassroomError::NotSignedIn(
            "the classroom profile is not signed in".to_string(),
        ));
    }
    page.navigate(ACCOUNTS_URL, settle)?;
    let url = page.url().unwrap_or_default();
    if !url.contains("myaccount.google.com") && !url.contains("accounts.google.com") {
        let host = url.split('/').nth(2).unwrap_or("");
        return Err(ClassroomError::NotSignedIn(format!(
            "signed out (Google redirected to {})",
            host
        )));
    }
    if url.contains("accounts.google.com") {
        return Err(ClassroomError::NotSignedIn(
            "the classroom profile is not signed in".to_string(),
        ));
    }

    let candidates = page.js(PROBE_JS)?;
    let (active, all) = parse_probe(&candidates);
    let emails = if active.is_empty() { all } else { active };
    if emails.len() > 1 {
        let list = emails.iter().cloned().collect::<Vec<_>>().join(", ");
        return Err(ClassroomError::other(format!(
            "signed in with multiple Google accounts ({}); use a classroom profile that holds only the school account",
            list
        )));
    }
    let Some(email) = emails.into_iter().next() else {
        return Err(ClassroomError::other(
            "signed in, but could not read the account address from the page; run `classroom whoami` and paste the email into ~/.config/classroom/config",
        ));
    };
    Ok(Identity {
        email,
        signed_in: true,
    })
}

fn parse_probe(value: &serde_json::Value) -> (BTreeSet<String>, BTreeSet<String>) {
    fn add_set(set: &mut BTreeSet<String>, value: Option<&serde_json::Value>) {
        if let Some(arr) = value.and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    if s.contains('@') {
                        set.insert(s.to_lowercase());
                    }
                }
            }
        }
    }
    let mut active = BTreeSet::new();
    let mut all = BTreeSet::new();
    if let Some(obj) = value.as_object() {
        add_set(&mut active, obj.get("active"));
        add_set(&mut all, obj.get("all"));
    } else if let Some(arr) = value.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                if s.contains('@') {
                    all.insert(s.to_lowercase());
                }
            }
        }
    }
    (active, all)
}

pub fn verify(page: &mut dyn Page, allowed: Option<&str>) -> Result<Identity, ClassroomError> {
    let allowed = allowed
        .map(str::to_string)
        .unwrap_or_else(expected_account)
        .trim()
        .to_lowercase();
    let ident = detect(page, 2.5)?;
    if !allowed.is_empty() && ident.email != allowed {
        return Err(ClassroomError::WrongAccount(format!(
            "the classroom profile is signed in as {}, but only {} is allowed. Sign out of the other account, or change `account=` in ~/.config/classroom/config",
            ident.email, allowed
        )));
    }
    if allowed.is_empty() {
        return Err(ClassroomError::other(format!(
            "signed in as {} but no account is configured; add\n    account={}\nto ~/.config/classroom/config to lock this profile to it",
            ident.email, ident.email
        )));
    }
    Ok(ident)
}
