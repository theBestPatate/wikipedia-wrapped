//! Browser history discovery.
//!
//! Design contract for this module (and the rest of the tool):
//!
//! * This module only ever inspects *metadata*: file existence, mtimes,
//!   INI/JSON config, and table *schemas*. It never selects `url` or
//!   `title`.
//! * Auto-discovery probes every candidate and keeps the one with the most
//!   Wikipedia visits.
//! * A candidate is always *copied* to a scratch file before any query
//!   runs, so the live browser DB is never touched.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One discovered database file plus enough provenance to explain the pick.
#[derive(Debug, Clone)]
// reason/mtime are retained for diagnostics; the probe-scored pick does not
// read them directly.
#[allow(dead_code)]
pub struct Candidate {
    pub browser: &'static str,
    pub profile: String,
    pub db_path: PathBuf,
    /// Short human reason the profile was chosen.
    pub reason: String,
    pub mtime: Option<SystemTime>,
}

/// The disk locations a browser might store profiles under, for this OS.
pub trait Discover {
    fn name(&self) -> &'static str;
    /// Root directories to scan, in priority order.
    fn roots(&self) -> Vec<PathBuf>;
    /// Given a root, find the profile dir that owns the history DB.
    fn profiles(&self, root: &Path) -> Vec<Candidate>;
}

// ---------------------------------------------------------------------------
// Filesystem helpers
// ---------------------------------------------------------------------------

fn mtime(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).ok().and_then(|m| m.modified().ok())
}

/// Is `db` a plausible browser-history sqlite file? exists + size > 0.
fn looks_like_sqlite(db: &Path) -> bool {
    match fs::metadata(db) {
        Ok(m) => m.is_file() && m.len() > 0,
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Firefox: parse profiles.ini
// ---------------------------------------------------------------------------

pub struct Firefox;

impl Discover for Firefox {
    fn name(&self) -> &'static str {
        "firefox"
    }

    fn roots(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(home) = dirs::home_dir() {
            v.push(home.join(".mozilla/firefox"));
            // Snap on Linux.
            v.push(home.join("snap/firefox/common/.mozilla/firefox"));
        }
        if let Some(appdata) = dirs::config_dir() {
            // %APPDATA%\Mozilla\Firefox on Windows; ~/Library/Application
            // Support/Firefox on macOS (harmless no-op elsewhere).
            v.push(appdata.join("Mozilla/Firefox"));
            v.push(appdata.join("Firefox"));
        }
        v
    }

    fn profiles(&self, root: &Path) -> Vec<Candidate> {
        let ini = root.join("profiles.ini");
        let text = match fs::read_to_string(&ini) {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        };
        let entries = parse_ini(&text);
        let mut out = Vec::new();
        // Two ways Firefox marks a default: [Install*] Default=<path>,
        // or a [ProfileN] block with `Default=1`.
        let mut default_path: Option<String> = None;
        for (section, kv) in &entries {
            if section.starts_with("Install") {
                if let Some(p) = kv.get("Default") {
                    default_path = Some(p.clone());
                }
            }
        }
        let default_name: Option<String> = entries
            .iter()
            .filter(|(s, _)| s.starts_with("Profile"))
            .find(|(_, kv)| kv.get("Default").map(|v| v == "1").unwrap_or(false))
            .and_then(|(_, kv)| kv.get("Path").cloned());

        for (section, kv) in &entries {
            if !section.starts_with("Profile") {
                continue;
            }
            let path = match kv.get("Path") {
                Some(p) => p,
                None => continue,
            };
            let is_default =
                Some(path) == default_path.as_ref() || Some(path.clone()) == default_name;
            let full = if kv.get("IsRelative").map(|v| v == "1").unwrap_or(true) {
                root.join(path)
            } else {
                PathBuf::from(path)
            };
            let db = full.join("places.sqlite");
            if !looks_like_sqlite(&db) {
                continue;
            }
            out.push(Candidate {
                browser: self.name(),
                profile: path.clone(),
                db_path: db.clone(),
                reason: if is_default {
                    "profiles.ini default".into()
                } else {
                    "profiles.ini entry".into()
                },
                mtime: mtime(&db),
            });
        }
        out
    }
}

/// Tiny INI parser: returns (section, key→value) pairs in file order.
fn parse_ini(text: &str) -> Vec<(String, std::collections::BTreeMap<String, String>)> {
    let mut out: Vec<(String, std::collections::BTreeMap<String, String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let name = &line[1..line.len() - 1];
            out.push((name.to_string(), Default::default()));
        } else if let Some((k, v)) = line.split_once('=') {
            if let Some((_, kv)) = out.last_mut() {
                kv.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Chromium family (Chrome, Chromium, Edge, Brave, Vivaldi)
// ---------------------------------------------------------------------------

pub struct Chromium {
    pub name: &'static str,
    pub root_suffix_linux: &'static str,
    pub root_suffix_windows: &'static str,
    pub root_suffix_macos: &'static str,
}

impl Discover for Chromium {
    fn name(&self) -> &'static str {
        self.name
    }

    fn roots(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(config) = dirs::config_dir() {
            // Linux: ~/.config/<suffix>
            v.push(config.join(self.root_suffix_linux));
        }
        if let Some(local) = dirs::data_local_dir() {
            // Windows: %LOCALAPPDATA%\<suffix>
            v.push(local.join(self.root_suffix_windows));
        }
        if cfg!(target_os = "macos") {
            // macOS: ~/Library/Application Support/<suffix>, no "User Data".
            if let Some(app) = dirs::config_dir() {
                v.push(app.join(self.root_suffix_macos));
            }
        }
        v
    }

    fn profiles(&self, root: &Path) -> Vec<Candidate> {
        if !root.is_dir() {
            return Vec::new();
        }
        // `Local State` (JSON) names the last-used profile in profile.last_used.
        let last_used = fs::read_to_string(root.join("Local State"))
            .ok()
            .and_then(|s| parse_last_used(&s));

        let mut found = Vec::new();
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let db = dir.join("History");
            if !looks_like_sqlite(&db) {
                continue;
            }
            let prof = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            let is_default = last_used.as_deref() == Some(prof.as_str());
            found.push(Candidate {
                browser: self.name,
                reason: if is_default {
                    "Local State last_used".into()
                } else {
                    "History file present".into()
                },
                profile: prof,
                mtime: mtime(&db),
                db_path: db,
            });
        }
        found
    }
}

/// Extract `"last_used": "Name"` from a Chromium `Local State` file without
/// pulling in a JSON dependency. Falls back to the last occurrence.
fn parse_last_used(text: &str) -> Option<String> {
    let key = "\"last_used\"";
    let mut start = 0;
    let mut last = None;
    while let Some(i) = text[start..].find(key) {
        let after = start + i + key.len();
        let rest = &text[after..];
        if let Some(colon) = rest.find(':') {
            let tail = &rest[colon + 1..];
            if let Some(q1) = tail.find('"') {
                let tail = &tail[q1 + 1..];
                if let Some(q2) = tail.find('"') {
                    last = Some(tail[..q2].to_string());
                }
            }
        }
        start = after;
    }
    last
}

// ---------------------------------------------------------------------------
// Top-level discovery
// ---------------------------------------------------------------------------

pub fn all_browsers() -> Vec<Box<dyn Discover>> {
    vec![
        Box::new(Firefox),
        Box::new(Chromium {
            name: "chrome",
            root_suffix_linux: "google-chrome",
            root_suffix_windows: "Google/Chrome/User Data",
            root_suffix_macos: "Google/Chrome",
        }),
        Box::new(Chromium {
            name: "chromium",
            root_suffix_linux: "chromium",
            root_suffix_windows: "Chromium/User Data",
            root_suffix_macos: "Chromium",
        }),
        Box::new(Chromium {
            name: "edge",
            root_suffix_linux: "microsoft-edge",
            root_suffix_windows: "Microsoft/Edge/User Data",
            root_suffix_macos: "Microsoft Edge",
        }),
        Box::new(Chromium {
            name: "brave",
            root_suffix_linux: "BraveSoftware/Brave-Browser",
            root_suffix_windows: "BraveSoftware/Brave-Browser/User Data",
            root_suffix_macos: "BraveSoftware/Brave-Browser",
        }),
        Box::new(Chromium {
            name: "vivaldi",
            root_suffix_linux: "vivaldi",
            root_suffix_windows: "Vivaldi/User Data",
            root_suffix_macos: "Vivaldi",
        }),
    ]
}

/// Enumerate every candidate across every browser. Deduplicated by db path.
pub fn discover_all() -> Vec<Candidate> {
    let mut out = Vec::new();
    for b in all_browsers() {
        for root in b.roots() {
            if !root.is_dir() {
                continue;
            }
            out.extend(b.profiles(&root));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| seen.insert(c.db_path.clone()));
    out
}
