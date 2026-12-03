//! Build-time step: inline the bundled web fonts into the HTML template.
//!
//! The design template (`template.html`) carries a `/*__FONTS__*/` marker
//! where the `@font-face` rules go. We base64-encode the five bundled
//! `.woff2` files (Latin subsets) and inject them, producing a fully
//! offline, self-contained template in OUT_DIR that the binary embeds.

use std::fs;
use std::path::Path;

fn main() {
    let template = fs::read_to_string("template.html").expect("read template.html");

    // (file, family, weight, style)
    #[rustfmt::skip]
    let faces: &[(&str, &str, &str, &str)] = &[
        ("assets/fonts/schibsted.woff2", "Schibsted Grotesk", "400 900", "normal"),
        ("assets/fonts/plexmono-400.woff2", "IBM Plex Mono", "400", "normal"),
        ("assets/fonts/plexmono-500.woff2", "IBM Plex Mono", "500", "normal"),
        ("assets/fonts/plexmono-600.woff2", "IBM Plex Mono", "600", "normal"),
        ("assets/fonts/newsreader.woff2", "Newsreader", "400 600", "normal"),
        ("assets/fonts/newsreader-italic.woff2", "Newsreader", "400 600", "italic"),
    ];

    let mut css = String::new();
    for (file, family, weight, style) in faces {
        println!("cargo:rerun-if-changed={file}");
        let bytes = fs::read(file).unwrap_or_else(|e| panic!("read {file}: {e}"));
        let b64 = base64(&bytes);
        css.push_str(&format!(
            "@font-face{{font-family:\"{family}\";font-style:{style};font-weight:{weight};\
             font-display:swap;src:url(data:font/woff2;base64,{b64}) format(\"woff2\")}}\n"
        ));
    }

    println!("cargo:rerun-if-changed=template.html");
    let out = template.replace("/*__FONTS__*/", &format!("<style>{css}</style>"));

    // Inline the ECharts library (raw JS) for offline charts.
    println!("cargo:rerun-if-changed=assets/echarts.min.js");
    let echarts = fs::read_to_string("assets/echarts.min.js").expect("read assets/echarts.min.js");
    let out = out.replace("/*__ECHARTS__*/", &echarts);
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    fs::write(Path::new(&out_dir).join("template.html"), out).expect("write template");
}

/// Minimal standard base64 (RFC 4648, with padding).
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
