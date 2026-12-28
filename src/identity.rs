use crate::cdp::Page;
use crate::profile::{expected_account, ClassroomError, ACCOUNTS_URL};
use std::collections::BTreeSet;

pub const PROBE_JS: &str = r#"
(() => {
  const out = new Set();
  const add = s => {
    if (!s) return;
    for (const m of String(s).matchAll(/[^@\s()<>]+@[^@\s()<>]+\.[a-z]{2,}/gi)) {
      out.add(m[0].toLowerCase());
    }
  };
  // Read-only: the avatar's aria-label is
  //   "Google Account: Name  \n(email@example.com)"
  // Clicking it would trigger a client-side navigation mid-evaluation.
  for (const el of document.querySelectorAll('[aria-label], [data-email], [title]')) {
    add(el.getAttribute('aria-label'));
    add(el.getAttribute('data-email'));
    add(el.getAttribute('title'));
  }
  for (const el of document.querySelectorAll('span, div, a')) {
    if (el.children.length === 0) add(el.textContent);
  }
  return [...out];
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
    let mut emails: BTreeSet<String> = BTreeSet::new();
    if let Some(arr) = candidates.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                if s.contains('@') {
                    emails.insert(s.to_lowercase());
                }
            }
        }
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
