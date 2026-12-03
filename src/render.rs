//! HTML report renderer: builds the `DATA`/`LABELS` the template's JS wants
//! and substitutes them into the template generated at build time from
//! `template.html` (fonts and ECharts inlined), via the
//! `__WRAPPED_DATA__` / `__WRAPPED_LABELS__` tokens.

use serde_json::{json, Value};

use crate::analyze::{Interest, Metrics};

const TEMPLATE: &str = include_str!(concat!(env!("OUT_DIR"), "/template.html"));

pub fn render(m: &Metrics, interest: &Interest, top_articles: &[String]) -> String {
    let data = build_data(m, interest);
    let labels = json!(top_articles).to_string();
    TEMPLATE
        .replace("__WRAPPED_DATA__", &data)
        .replace("__WRAPPED_LABELS__", &labels)
}

fn build_data(m: &Metrics, interest: &Interest) -> String {
    let peak = m.hourly.iter().copied().max().unwrap_or(1).max(1);
    let hours: Vec<i64> = m
        .hourly
        .iter()
        .map(|&c| (c * 100 + peak / 2) / peak)
        .collect();

    let busy = m.busiest_hour.unwrap_or(0) as usize;
    let second = (0..24)
        .filter(|&h| h != busy)
        .max_by_key(|&h| m.hourly[h])
        .map(|h| h as i64)
        .unwrap_or(0);

    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let wpeak = m.weekday.iter().copied().max().unwrap_or(1).max(1);
    let weekdays: Vec<Value> = (0..7)
        .map(|i| {
            let pct = (m.weekday[i] * 100 + wpeak / 2) / wpeak;
            json!([NAMES[i], pct])
        })
        .collect();

    let busiest_day = m
        .busiest_day
        .as_ref()
        .map(|d| json!({"label": month_day(&d.date), "visits": d.visits}))
        .unwrap_or_else(|| json!({"label": "—", "visits": 0}));

    let obsessions: Vec<Value> = interest
        .obsessions
        .iter()
        .map(|a| json!({"t": a.name, "v": a.visits, "meta": obsession_meta(a)}))
        .collect();

    let stalks: Vec<Value> = interest
        .stalks
        .iter()
        .map(|a| json!({"t": a.name, "v": a.visits, "months": a.months, "since": since_label(&a.first_seen)}))
        .collect();

    let once = m.one_hit_wonders.articles;
    let of = m.unique_articles;

    let mut facts: Vec<Value> = Vec::new();
    let med = m.median_session_size.unwrap_or(0.0);
    facts.push(json!({"n": m.session_count, "d": 0, "s": "",
        "t": format!("reading sessions, median {:.0} visit{}", med, if med == 1.0 { "" } else { "s" })}));
    if let Some(d) = &m.deep_dive {
        facts.push(json!({"n": d.distinct_articles, "d": 0, "s": "",
            "t": format!("distinct articles on your deepest day, {}", month_day(&d.date))}));
    }
    if let Some(w) = &m.lost_weekend {
        facts.push(json!({"n": w.visits, "d": 0, "s": "", "cite": true,
            "t": format!("visits in your lost weekend, {} to {}", month_day(&w.start_date), end_day(&w.start_date, w.days))}));
    }
    facts.push(json!({"n": round1(m.late_night.pct), "d": 1, "s": "%",
        "t": format!("late-night visits between 23:00 and 05:00 ({} visits)", m.late_night.visits)}));
    if let Some(s) = &m.longest_session {
        facts.push(json!({"n": s.visits, "d": 0, "s": "", "wide": true,
            "t": format!("visits in your longest binge, {} minutes on {}", s.span_minutes, month_day(&s.date))}));
    }

    json!({
        "year": m.scope_year,
        "visits": m.total_visits,
        "unique": m.unique_articles,
        "days": m.span_days.unwrap_or(0),
        "busiestDay": busiest_day,
        "busiestHour": m.busiest_hour.unwrap_or(0),
        "hours": hours,
        "hourCounts": m.hourly,
        "secondHour": second,
        "weekdays": weekdays,
        "obsessions": obsessions,
        "stalks": stalks,
        "plus": m.stalk_count,
        "once": {"n": once, "of": of},
        "facts": facts,
        "chrono": m.chronotype.kind,
    })
    .to_string()
}

fn obsession_meta(a: &crate::analyze::InterestArticle) -> Vec<String> {
    let mut v = Vec::new();
    if a.months > 1 {
        v.push(format!("{} months", a.months));
    }
    if let (Some(f), Some(l)) = (&a.first_seen, &a.last_seen) {
        let fs = short_date(f);
        let ls = short_date(l);
        if fs == ls {
            v.push(fs);
        } else {
            v.push(format!("{fs} → {ls}"));
        }
    }
    v
}

fn month_day(s: &str) -> String {
    let s = s.trim();
    let parts: Vec<&str> = s.split(&[' ', '-'][..]).collect();
    if parts.len() >= 3 {
        let mon = month_abbr(parts[1]);
        let day: u32 = parts[2].parse().unwrap_or(0);
        format!("{mon} {day}")
    } else {
        s.to_string()
    }
}

fn end_day(start: &str, _days: i64) -> String {
    let parts: Vec<&str> = start.split('-').collect();
    if parts.len() == 3 {
        if let Ok(d) = parts[2].parse::<u32>() {
            return format!("{} {}", month_abbr(parts[1]), d + 1);
        }
    }
    start.to_string()
}

fn since_label(first: &Option<String>) -> String {
    match first {
        Some(f) => {
            let date = f.split(' ').next().unwrap_or(f);
            let parts: Vec<&str> = date.split('-').collect();
            if parts.len() >= 2 {
                format!("{} {}", month_abbr(parts[1]), parts[0])
            } else {
                date.to_string()
            }
        }
        None => "—".into(),
    }
}

fn short_date(s: &str) -> String {
    let date = s.split(' ').next().unwrap_or(s);
    month_day(date)
}

fn month_abbr(m: &str) -> &'static str {
    match m.parse::<u32>().unwrap_or(0) {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}
