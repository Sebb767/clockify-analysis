//! Simple file cache in the user's cache directory
//! (`$XDG_CACHE_HOME/clockify-analysis`, falling back to `~/.cache/clockify-analysis`).
//! `read` judges freshness by file modification time; `load` leaves that to the caller.
//! Cache failures never fail the app.

use std::{
    ffi::OsString,
    path::PathBuf,
    time::{Duration, SystemTime},
};

const APP_DIR: &str = "clockify-analysis";
pub const TIME_ENTRIES: &str = "time-entries-by-month";
/// Range-keyed layout used before; only removed.
pub const LEGACY_TIME_ENTRIES: &str = "time-entries";
pub const USER: &str = "user";

fn resolve_dir(xdg_cache_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    // Per the XDG spec, relative paths in XDG_CACHE_HOME are invalid and ignored.
    let base = xdg_cache_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join(APP_DIR))
}

/// Directory for one API key's `category`, e.g. `~/.cache/clockify-analysis/<scope>/user`.
fn category_dir(scope: &str, category: &str) -> Option<PathBuf> {
    resolve_dir(std::env::var_os("XDG_CACHE_HOME"), std::env::var_os("HOME"))
        .map(|d| d.join(scope).join(category))
}

/// Derives a cache scope from the API key, so each key gets its own cache and the key
/// itself never appears on disk. FNV-1a is used because it is stable across Rust versions.
pub fn scope_for_api_key(api_key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in api_key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Turns a key into a safe file name.
fn file_name(key: &str) -> String {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{safe}.json")
}

/// Returns the cached contents for `key` if they are younger than `ttl`.
pub fn read(scope: &str, category: &str, key: &str, ttl: Duration) -> Option<String> {
    let path = category_dir(scope, category)?.join(file_name(key));
    let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
    let age = SystemTime::now().duration_since(modified).ok()?;
    if age > ttl {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Returns the cached contents for `key` regardless of age.
pub fn load(scope: &str, category: &str, key: &str) -> Option<String> {
    std::fs::read_to_string(category_dir(scope, category)?.join(file_name(key))).ok()
}

pub fn write(scope: &str, category: &str, key: &str, contents: &str) {
    let Some(dir) = category_dir(scope, category) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_ok() {
        std::fs::write(dir.join(file_name(key)), contents).ok();
    }
}

/// Drops everything cached in `category` for this scope.
pub fn clear(scope: &str, category: &str) {
    if let Some(dir) = category_dir(scope, category) {
        std::fs::remove_dir_all(dir).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_absolute_xdg_cache_home() {
        let dir = resolve_dir(Some("/var/cache/me".into()), Some("/home/me".into()));
        assert_eq!(dir, Some(PathBuf::from("/var/cache/me/clockify-analysis")));
    }

    #[test]
    fn ignores_relative_xdg_cache_home() {
        let dir = resolve_dir(Some("relative/cache".into()), Some("/home/me".into()));
        assert_eq!(
            dir,
            Some(PathBuf::from("/home/me/.cache/clockify-analysis"))
        );
    }

    #[test]
    fn falls_back_to_home_cache() {
        let dir = resolve_dir(None, Some("/home/me".into()));
        assert_eq!(
            dir,
            Some(PathBuf::from("/home/me/.cache/clockify-analysis"))
        );
    }

    #[test]
    fn no_dir_without_home() {
        assert_eq!(resolve_dir(None, None), None);
    }

    #[test]
    fn file_name_is_sanitized() {
        assert_eq!(file_name("a/b:c.d_e-f"), "a-b-c-d_e-f.json");
    }

    #[test]
    fn scope_differs_per_api_key_and_is_stable() {
        assert_eq!(scope_for_api_key("abc"), scope_for_api_key("abc"));
        assert_ne!(scope_for_api_key("abc"), scope_for_api_key("abd"));
        // FNV-1a test vector for "a".
        assert_eq!(scope_for_api_key("a"), "af63dc4c8601ec8c");
    }
}
