use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const CLASSROOM_URL: &str = "https://classroom.google.com/";
pub const ACCOUNTS_URL: &str = "https://myaccount.google.com/";
pub const SIGNIN_URL: &str =
    "https://accounts.google.com/AccountChooser?continue=https://classroom.google.com/";

#[derive(Debug, Clone)]
pub enum ClassroomError {
    NotSignedIn(String),
    WrongAccount(String),
    Other(String),
}

impl ClassroomError {
    pub fn other(message: impl Into<String>) -> Self {
        ClassroomError::Other(message.into())
    }
}

impl fmt::Display for ClassroomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClassroomError::NotSignedIn(m) => write!(f, "{}", m),
            ClassroomError::WrongAccount(m) => write!(f, "{}", m),
            ClassroomError::Other(m) => write!(f, "{}", m),
        }
    }
}

impl std::error::Error for ClassroomError {}

pub fn chrome() -> String {
    env::var("CLASSROOM_CHROME").unwrap_or_else(|_| "/usr/bin/google-chrome".to_string())
}

pub fn display() -> String {
    env::var("CLASSROOM_DISPLAY").unwrap_or_else(|_| ":1".to_string())
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn profile_dir() -> PathBuf {
    match env::var("CLASSROOM_PROFILE") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => home_dir().join(".config").join("classroom-chrome-profile"),
    }
}

pub fn config_path() -> PathBuf {
    let base = match env::var("CLASSROOM_CONFIG_DIR") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => home_dir().join(".config").join("classroom"),
    };
    base.join("config")
}

pub fn load_config() -> HashMap<String, String> {
    let path = match env::var("CLASSROOM_CONFIG") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => config_path(),
    };
    let mut out = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || !line.contains('=') {
            continue;
        }
        let (k, v) = line.split_once('=').unwrap();
        let value = v.trim().trim_matches('"').trim_matches('\'').to_string();
        out.insert(k.trim().to_lowercase(), value);
    }
    out
}

pub fn expected_account() -> String {
    let raw = match env::var("CLASSROOM_ACCOUNT") {
        Ok(a) if !a.trim().is_empty() => a,
        _ => load_config().get("account").cloned().unwrap_or_default(),
    };
    raw.trim().to_lowercase()
}

pub fn cdp_port() -> u16 {
    env::var("CLASSROOM_CDP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(9351)
}

fn port_free(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err()
}

fn decode_chunked(mut body: &[u8]) -> Result<Vec<u8>, ClassroomError> {
    let mut out = Vec::new();
    while let Some(pos) = body.windows(2).position(|w| w == b"\r\n") {
        let size_line = String::from_utf8_lossy(&body[..pos]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|e| ClassroomError::other(format!("bad chunked response: {}", e)))?;
        body = &body[pos + 2..];
        if size == 0 {
            break;
        }
        if body.len() < size {
            break;
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size..];
        if body.starts_with(b"\r\n") {
            body = &body[2..];
        }
    }
    Ok(out)
}

fn http_request(method: &str, port: u16, path: &str) -> Result<Vec<u8>, ClassroomError> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| {
        ClassroomError::other(format!("cannot reach devtools on port {}: {}", port, e))
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        method, path, port
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| ClassroomError::other(format!("devtools write failed: {}", e)))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| ClassroomError::other(format!("devtools read failed: {}", e)))?;
    let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err(ClassroomError::other("devtools response had no headers"));
    };
    let headers = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
    let status = headers.lines().next().unwrap_or("");
    if !status.contains(" 200") {
        return Err(ClassroomError::other(format!(
            "devtools request {} {} failed: {}",
            method, path, status
        )));
    }
    let body = &buf[pos + 4..];
    if headers.contains("transfer-encoding: chunked") {
        decode_chunked(body)
    } else {
        Ok(body.to_vec())
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub struct Browser {
    pub port: u16,
    pub proc: Option<Child>,
}

impl Browser {
    pub fn new(port: u16) -> Self {
        Self { port, proc: None }
    }

    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn json(&self, path: &str) -> Result<Value, ClassroomError> {
        self.request(path, "GET")
    }

    pub fn request(&self, path: &str, method: &str) -> Result<Value, ClassroomError> {
        let body = http_request(method, self.port, path)?;
        if body.is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_slice(&body)
            .map_err(|e| ClassroomError::other(format!("invalid JSON from devtools: {}", e)))
    }

    pub fn tabs(&self) -> Result<Vec<Value>, ClassroomError> {
        let value = self.json("/json/list")?;
        Ok(value.as_array().cloned().unwrap_or_default())
    }

    pub fn classroom_tab(&self) -> Option<Value> {
        let tabs = self.tabs().ok()?;
        tabs.into_iter().find(|t| {
            t.get("type").and_then(Value::as_str) == Some("page")
                && t.get("url")
                    .and_then(Value::as_str)
                    .map(|u| u.contains("classroom-cli"))
                    .unwrap_or(false)
        })
    }

    pub fn tab(&self, match_: Option<&str>) -> Option<Value> {
        let pages: Vec<Value> = self
            .tabs()
            .ok()?
            .into_iter()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            .collect();
        let Some(match_) = match_ else {
            return pages.into_iter().next();
        };
        let live: Vec<Value> = pages
            .iter()
            .filter(|t| {
                !t.get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .contains("__blank")
            })
            .cloned()
            .collect();
        let search = if live.is_empty() { &pages } else { &live };
        search
            .iter()
            .find(|t| {
                t.get("url")
                    .and_then(Value::as_str)
                    .map(|u| u.contains(match_))
                    .unwrap_or(false)
            })
            .cloned()
    }

    pub fn open_tab(&self, url: &str) -> Result<Value, ClassroomError> {
        let encoded = percent_encode(url);
        self.request(&format!("/json/new?{}", encoded), "PUT")
    }

    pub fn close(&mut self) {
        if let Some(proc) = &mut self.proc {
            if proc.try_wait().ok().flatten().is_none() {
                let _ = proc.kill();
                let _ = proc.wait();
            }
        }
    }
}

pub fn launch(
    headed: bool,
    port: Option<u16>,
    url: &str,
    wait: f64,
) -> Result<Browser, ClassroomError> {
    let port = port.unwrap_or_else(cdp_port);
    if !port_free(port) {
        return Err(ClassroomError::other(format!(
            "port {} is already in use; is a classroom Chrome already running? close it or set CLASSROOM_CDP_PORT",
            port
        )));
    }
    let profile = profile_dir();
    fs::create_dir_all(&profile)
        .map_err(|e| ClassroomError::other(format!("could not create profile dir: {}", e)))?;
    let mut args = vec![
        format!("--user-data-dir={}", profile.display()),
        format!("--remote-debugging-port={}", port),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-session-crashed-bubble".to_string(),
        "--hide-crash-restore-bubble".to_string(),
        "--window-size=1400,900".to_string(),
    ];
    let mut cmd = Command::new(chrome());
    if headed {
        args.push("--window-position=0,0".to_string());
        cmd.env("DISPLAY", display());
    } else {
        args.push("--headless=new".to_string());
        args.push("--ozone-platform=headless".to_string());
    }
    args.push(url.to_string());
    cmd.args(&args);
    let log_path = profile.join("chrome.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| ClassroomError::other(format!("could not open chrome log: {}", e)))?;
    let log_err = log
        .try_clone()
        .map_err(|e| ClassroomError::other(format!("could not clone chrome log: {}", e)))?;
    cmd.stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd
        .spawn()
        .map_err(|e| ClassroomError::other(format!("could not start Chrome: {}", e)))?;
    let browser = Browser {
        port,
        proc: Some(child),
    };
    let deadline = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
    while Instant::now() < deadline {
        if browser.json("/json/version").is_ok() {
            return Ok(browser);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(ClassroomError::other(
        "Chrome did not open a debugging port; check your display",
    ))
}

pub fn reset_profile() {
    let path = profile_dir();
    if path.exists() {
        let _ = fs::remove_dir_all(path);
    }
}
