use crate::profile::{Browser, ClassroomError};
use serde_json::{json, Value};
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::Message;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::WebSocket;

pub trait Page {
    fn url(&mut self) -> Result<String, ClassroomError>;
    fn navigate(&mut self, url: &str, wait_secs: f64) -> Result<(), ClassroomError>;
    fn js(&mut self, expression: &str) -> Result<Value, ClassroomError>;
    fn wait_for(&mut self, predicate_js: &str, timeout: f64) -> bool;
}

pub struct Tab {
    ws: Option<WebSocket<MaybeTlsStream<TcpStream>>>,
    ws_url: String,
    next_id: u64,
}

impl Tab {
    pub fn new(target: &Value) -> Result<Self, ClassroomError> {
        let ws_url = target
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| ClassroomError::other("devtools target has no webSocketDebuggerUrl"))?
            .to_string();
        Ok(Self {
            ws: None,
            ws_url,
            next_id: 0,
        })
    }

    pub fn connect(&mut self) -> Result<(), ClassroomError> {
        if self.ws.is_some() {
            return Ok(());
        }
        let mut request = self
            .ws_url
            .as_str()
            .into_client_request()
            .map_err(|e| ClassroomError::other(format!("bad devtools url: {}", e)))?;
        request.headers_mut().remove("Origin");
        let (ws, _resp) = tungstenite::connect(request)
            .map_err(|e| ClassroomError::other(format!("devtools connection failed: {}", e)))?;
        self.ws = Some(ws);
        Ok(())
    }

    pub fn close(&mut self) {
        if let Some(mut ws) = self.ws.take() {
            let _ = ws.close(None);
        }
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        if let Some(ws) = self.ws.as_mut() {
            if let MaybeTlsStream::Plain(stream) = ws.get_mut() {
                let _ = stream.set_read_timeout(timeout);
            }
        }
    }

    fn recv_message(&mut self) -> Result<Message, tungstenite::Error> {
        match self.ws.as_mut() {
            Some(ws) => ws.read(),
            None => Err(tungstenite::Error::ConnectionClosed),
        }
    }

    fn send(&mut self, method: &str, params: Value) -> Result<Value, ClassroomError> {
        if self.ws.is_none() {
            self.connect()?;
        }
        self.next_id += 1;
        let msg_id = self.next_id;
        let payload = json!({"id": msg_id, "method": method, "params": params});
        {
            let ws = self.ws.as_mut().unwrap();
            ws.send(Message::Text(payload.to_string().into()))
                .map_err(|e| ClassroomError::other(format!("devtools send failed: {}", e)))?;
        }
        loop {
            let msg = match self.recv_message() {
                Ok(m) => m,
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => continue,
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::TimedOut => continue,
                Err(tungstenite::Error::ConnectionClosed)
                | Err(tungstenite::Error::AlreadyClosed) => {
                    return Err(ClassroomError::other("devtools connection closed"));
                }
                Err(e) => {
                    return Err(ClassroomError::other(format!(
                        "devtools read failed: {}",
                        e
                    )))
                }
            };
            let text = match msg {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
                Message::Close(_) => {
                    return Err(ClassroomError::other("devtools connection closed"))
                }
            };
            if text.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if value.get("id").and_then(Value::as_u64) == Some(msg_id) {
                if let Some(error) = value.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error");
                    return Err(ClassroomError::other(format!(
                        "{} failed: {}",
                        method, message
                    )));
                }
                return Ok(value.get("result").cloned().unwrap_or_else(|| json!({})));
            }
        }
    }

    pub fn wait_event(&mut self, method: &str, timeout: f64) -> Option<Value> {
        if self.ws.is_none() && self.connect().is_err() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        self.set_read_timeout(Some(Duration::from_millis(1000)));
        let mut found = None;
        while Instant::now() < deadline {
            match self.recv_message() {
                Ok(Message::Text(t)) => {
                    let text = t.to_string();
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if value.get("method").and_then(Value::as_str) == Some(method) {
                            found = Some(value.get("params").cloned().unwrap_or_else(|| json!({})));
                            break;
                        }
                    }
                }
                Ok(Message::Binary(b)) => {
                    let text = String::from_utf8_lossy(&b);
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if value.get("method").and_then(Value::as_str) == Some(method) {
                            found = Some(value.get("params").cloned().unwrap_or_else(|| json!({})));
                            break;
                        }
                    }
                }
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
        self.set_read_timeout(Some(Duration::from_secs(60)));
        found
    }

    pub fn js_timeout(&mut self, expression: &str, timeout: f64) -> Result<Value, ClassroomError> {
        let result = self.send(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "awaitPromise": true,
                "returnByValue": true,
                "userGesture": true,
                "timeout": (timeout * 1000.0) as i64,
            }),
        )?;
        if let Some(detail) = result.get("exceptionDetails") {
            let text = detail
                .get("exception")
                .and_then(|e| e.get("description"))
                .and_then(Value::as_str)
                .or_else(|| detail.get("text").and_then(Value::as_str))
                .unwrap_or("");
            let first = text.lines().next().unwrap_or("");
            return Err(ClassroomError::other(format!(
                "page script error: {}",
                first
            )));
        }
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub fn wait_ready(&mut self, extra: f64, timeout: f64) {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        let mut stable = 0;
        while Instant::now() < deadline {
            let url = match self.js_timeout("location.href", 40.0) {
                Ok(Value::String(s)) => s,
                _ => String::new(),
            };
            let state = match self.js_timeout("document.readyState", 40.0) {
                Ok(Value::String(s)) => s,
                _ => String::new(),
            };
            if !url.is_empty() && !url.starts_with("about:") && state == "complete" {
                stable += 1;
                if stable >= 2 {
                    break;
                }
            } else {
                stable = 0;
            }
            std::thread::sleep(Duration::from_millis(350));
        }
        if extra > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(extra));
        }
    }

    pub fn navigate_tab(&mut self, url: &str, wait: f64) -> Result<(), ClassroomError> {
        self.send("Page.enable", json!({}))?;
        self.send("Page.navigate", json!({"url": url}))?;
        self.wait_event("Page.loadEventFired", 45.0);
        self.wait_ready(wait, 45.0);
        Ok(())
    }

    pub fn wait_for_js(&mut self, predicate_js: &str, timeout: f64) -> bool {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        let expr = format!("Boolean({})", predicate_js);
        while Instant::now() < deadline {
            if let Ok(value) = self.js_timeout(&expr, 40.0) {
                if value.as_bool() == Some(true) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        false
    }
}

impl Page for Tab {
    fn url(&mut self) -> Result<String, ClassroomError> {
        match self.js_timeout("location.href", 40.0)? {
            Value::String(s) => Ok(s),
            _ => Ok(String::new()),
        }
    }

    fn navigate(&mut self, url: &str, wait_secs: f64) -> Result<(), ClassroomError> {
        self.navigate_tab(url, wait_secs)
    }

    fn js(&mut self, expression: &str) -> Result<Value, ClassroomError> {
        self.js_timeout(expression, 40.0)
    }

    fn wait_for(&mut self, predicate_js: &str, timeout: f64) -> bool {
        self.wait_for_js(predicate_js, timeout)
    }
}

pub const WORK_TAB_URL: &str = "https://classroom.google.com/h?classroom-cli=1";
static WORK_TAB_ID: Mutex<Option<String>> = Mutex::new(None);

fn find_work_tab(browser: &Browser) -> Result<Option<Value>, ClassroomError> {
    let tabs = browser.tabs()?;
    let pages: Vec<Value> = tabs
        .into_iter()
        .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
        .collect();
    let mut guard = WORK_TAB_ID.lock().unwrap();
    if let Some(id) = guard.clone() {
        if let Some(found) = pages
            .iter()
            .find(|t| t.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            return Ok(Some(found.clone()));
        }
        *guard = None;
    }
    for t in &pages {
        if t.get("url")
            .and_then(Value::as_str)
            .map(|u| u.contains("classroom-cli"))
            .unwrap_or(false)
        {
            *guard = t.get("id").and_then(Value::as_str).map(str::to_string);
            return Ok(Some(t.clone()));
        }
    }
    Ok(None)
}

pub fn work_tab(browser: &Browser, url: &str, settle: f64) -> Result<Tab, ClassroomError> {
    let mut target = find_work_tab(browser)?;
    if target.is_none() {
        let opened = browser.open_tab(WORK_TAB_URL)?;
        std::thread::sleep(Duration::from_secs(1));
        match find_work_tab(browser)? {
            Some(found) => target = Some(found),
            None => {
                let id = opened.get("id").and_then(Value::as_str).map(str::to_string);
                if let Some(id) = id {
                    *WORK_TAB_ID.lock().unwrap() = Some(id);
                }
                target = Some(opened);
            }
        }
    }
    let target = target.unwrap();
    let mut tab = Tab::new(&target)?;
    tab.connect()?;
    tab.navigate(url, settle)?;
    Ok(tab)
}
