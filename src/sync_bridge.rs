use crate::profile::home_dir;
use serde_json::Value;

pub fn msl_available() -> bool {
    home_dir().join("msl").is_dir()
}

pub fn skyward_available() -> bool {
    home_dir().join("skyward").is_dir()
}

pub fn skyward_items() -> Result<Vec<Value>, String> {
    if !skyward_available() {
        return Err("the skyward package isn't importable (expected ~/skyward)".to_string());
    }
    Err("the skyward integration is not available in this Rust build".to_string())
}
