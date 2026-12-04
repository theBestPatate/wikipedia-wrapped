//! wikipedia-wrapped — build your "Wikipedia Wrapped" and open it.
//!
//! No flags. Finds the browser history on this machine, copies it safely,
//! computes your year in Wikipedia, writes a single self-contained HTML file,
//! and opens it in your default browser. Everything stays local.

mod analyze;
mod browser;
mod copy;
mod render;

use copy::{snapshot, Family};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    // Only -h/--help is accepted; everything else is ignored for simplicity.
    for a in std::env::args().skip(1) {
        if a == "-h" || a == "--help" {
            print_help();
            return ExitCode::SUCCESS;
        }
    }

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "wikipedia-wrapped\n\
         \n\
         Finds your browser history, builds your year in Wikipedia as a single\n\
         HTML file, and opens it. No options; nothing leaves your machine."
    );
}

fn run() -> Result<(), String> {
    let cands = browser::discover_all();
    if cands.is_empty() {
        return Err("no browser history database found on this machine".into());
    }

    // Pick the database with the most Wikipedia visits.
    let mut best: Option<(Family, copy::Snapshot, &'static str, String)> = None;
    let mut best_n = -1i64;
    for c in &cands {
        let fam = match Family::from_browser(c.browser) {
            Some(f) => f,
            None => continue,
        };
        let snap = match snapshot(&c.db_path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        match snap.validate_and_probe(fam) {
            Ok(n) if n > best_n => {
                best_n = n;
                best = Some((fam, snap, c.browser, c.profile.clone()));
            }
            _ => {}
        }
    }

    let (fam, snap, name, profile) = best.ok_or_else(|| {
        "found browser history but none contained readable Wikipedia visits".to_string()
    })?;
    eprintln!("reading {name} ({profile})");

    let path = write_report(&snap, fam)?;
    eprintln!("wrote {path}");
    open_in_browser(&path);
    Ok(())
}

fn write_report(snap: &copy::Snapshot, fam: Family) -> Result<String, String> {
    let m = analyze::analyze(&snap.conn, fam).map_err(|e| format!("analysis failed: {e}"))?;
    let interest =
        analyze::analyze_interest(&snap.conn, fam).map_err(|e| format!("readings failed: {e}"))?;
    let top = analyze::analyze_top_articles(&snap.conn, fam, 10)
        .map_err(|e| format!("top articles failed: {e}"))?;

    let html = render::render(&m, &interest, &top);
    let name = format!("wikipedia-wrapped-{}.html", m.scope_year);
    std::fs::write(&name, html).map_err(|e| format!("writing {name}: {e}"))?;
    Ok(name)
}

fn open_in_browser(path: &str) {
    // Best-effort: hand the file to the OS default handler.
    use std::process::Stdio;
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd")
        .args(["/C", "start", "", path])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    eprintln!("open {path} in your browser");
}
