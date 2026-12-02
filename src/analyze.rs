//! Metrics derived from a validated browser snapshot.
//!

use rusqlite::{Connection, Result as SqlResult};

use crate::copy::Family;

/// Gap between consecutive visits above which we consider a new session.
const SESSION_GAP_US: i64 = 30 * 60 * 1_000_000;
/// A "stalk" is an article revisited in at least this many distinct months.
const STALK_MONTHS: i64 = 3;
/// Visits at or after this hour (local) count as "late night".
const LATE_NIGHT_FROM: u32 = 23;
/// ... and before this hour the next morning.
const LATE_NIGHT_TO: u32 = 5;

#[derive(Debug, Clone)]
pub struct Metrics {
    /// Local calendar year this analysis is scoped to.
    pub scope_year: i64,
    // Cheap totals.
    pub total_visits: i64,
    pub unique_articles: i64,
    pub first_visit: Option<String>,
    pub last_visit: Option<String>,
    pub span_days: Option<i64>,

    // Busiest single things.
    pub busiest_day: Option<DayCount>,
    pub busiest_hour: Option<u32>,
    pub busiest_weekday: Option<String>,
    pub busiest_session: Option<Session>,

    // Distributions.
    pub hourly: [i64; 24],
    pub weekday: [i64; 7],
    pub revisit_buckets: Vec<RevisitBucket>,
    pub one_hit_wonders: OneHit,

    // Sessions.
    pub longest_session: Option<Session>,
    pub session_count: i64,
    pub median_session_size: Option<f64>,

    // Wrapped cards.
    pub obsessions: Vec<i64>,
    pub stalk_count: i64,
    pub deep_dive: Option<DeepDive>,
    pub lost_weekend: Option<LostWeekend>,
    pub late_night: LateNight,
    pub chronotype: Chronotype,
}

#[derive(Debug, Clone)]
pub struct DayCount {
    pub date: String,
    pub visits: i64,
}

#[derive(Debug, Clone)]
pub struct RevisitBucket {
    pub per_article: i64,
    pub articles: i64,
}

#[derive(Debug, Clone)]
pub struct OneHit {
    pub articles: i64,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub date: String,
    pub visits: i64,
    pub span_minutes: i64,
}

#[derive(Debug, Clone)]
pub struct DeepDive {
    pub date: String,
    pub distinct_articles: i64,
}

#[derive(Debug, Clone)]
pub struct LostWeekend {
    pub start_date: String,
    pub visits: i64,
    pub days: i64,
}

#[derive(Debug, Clone)]
pub struct LateNight {
    pub visits: i64,
    pub pct: f64,
}

#[derive(Debug, Clone)]
pub struct Chronotype {
    pub kind: String,
}

/// One article with an identity and time data
#[derive(Debug, Clone)]
pub struct InterestArticle {
    pub name: String,
    pub visits: i64,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    /// Distinct months this article was touched in.
    pub months: i64,
}

/// The "articles that interested you"
#[derive(Debug, Clone)]
pub struct Interest {
    /// Top-3 most-visited this year.
    pub obsessions: Vec<InterestArticle>,
    /// Top-3 revisited across the most months, all-time.
    pub stalks: Vec<InterestArticle>,
}

pub fn analyze(conn: &Connection, family: Family) -> SqlResult<Metrics> {
    let mut m = Metrics {
        scope_year: 0,
        total_visits: 0,
        unique_articles: 0,
        first_visit: None,
        last_visit: None,
        span_days: None,
        busiest_day: None,
        busiest_hour: None,
        busiest_weekday: None,
        busiest_session: None,
        hourly: [0; 24],
        weekday: [0; 7],
        revisit_buckets: Vec::new(),
        one_hit_wonders: OneHit { articles: 0 },
        longest_session: None,
        session_count: 0,
        median_session_size: None,
        obsessions: Vec::new(),
        stalk_count: 0,
        deep_dive: None,
        lost_weekend: None,
        late_night: LateNight {
            visits: 0,
            pct: 0.0,
        },
        chronotype: Chronotype {
            kind: "unknown".into(),
        },
    };

    let year: i64 = conn.query_row(
        "SELECT CAST(strftime('%Y','now','localtime') AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    m.scope_year = year;

    totals(conn, family, year, &mut m)?;
    distributions(conn, family, year, &mut m)?;
    revisit(conn, family, year, &mut m)?;
    sessions(conn, family, year, &mut m)?;
    wrapped(conn, family, year, &mut m)?;
    Ok(m)
}

// ---------------------------------------------------------------------------
// Per-family SQL fragments.
//
// Both families normalise to the same four-column view:
//     place_id, visit_date_us (µs, Unix epoch), local_hour, local_date
// so every metric below is written once. The epoch differs (Chromium counts
// from 1601-01-01) and is the only thing the two branches disagree on.
// ---------------------------------------------------------------------------

/// The constant every query joins against. Kept as a function so the WHERE
/// (article filter, `hidden`) is defined exactly once.
fn visits_cte(family: Family, year: Option<i64>) -> String {
    // The year window applies to every metric built on `v`. `None` means
    // all-time, used only for the deliberately global "stalks" card.
    let win = match year {
        Some(y) => format!(" AND v.local_date >= '{y}-01-01' AND v.local_date <= '{y}-12-31'"),
        None => String::new(),
    };
    // `win` filters on the derived `local_date`, so it must wrap `v` rather
    // than live inside it. We add a second CTE `vt` and point every query at
    // it; the body of `v` is unchanged.
    let body = match family {
        Family::Firefox => {
            "WITH v AS ( \
                 SELECT hv.place_id AS place_id, \
                        hv.visit_date AS visit_us, \
                        CAST(strftime('%H', hv.visit_date/1000000, 'unixepoch', 'localtime') AS INTEGER) AS local_hour, \
                        DATE(hv.visit_date/1000000, 'unixepoch', 'localtime') AS local_date \
                 FROM moz_historyvisits hv \
                 JOIN moz_places p ON p.id = hv.place_id \
                 WHERE p.url LIKE '%wikipedia.org/wiki/%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Special:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Main_Page%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/File:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Image:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Category:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Talk:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/User:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Wikipedia:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Portal:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Template:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Help:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Module:%' \
                   AND p.url NOT LIKE '%wikipedia.org/wiki/Draft:%' \
                   AND p.hidden = 0 )"
        }
        Family::Chromium => {
            // 11644473600000000 µs = seconds between 1601-01-01 and 1970-01-01.
            "WITH v AS ( \
                 SELECT vis.url AS place_id, \
                        (vis.visit_time - 11644473600000000) AS visit_us, \
                        CAST(strftime('%H', (vis.visit_time - 11644473600000000)/1000000, 'unixepoch', 'localtime') AS INTEGER) AS local_hour, \
                        DATE((vis.visit_time - 11644473600000000)/1000000, 'unixepoch', 'localtime') AS local_date \
                 FROM visits vis \
                 JOIN urls u ON u.id = vis.url \
                 WHERE u.url LIKE '%wikipedia.org/wiki/%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Special:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Main_Page%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/File:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Image:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Category:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Talk:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/User:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Wikipedia:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Portal:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Template:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Help:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Module:%' \
                   AND u.url NOT LIKE '%wikipedia.org/wiki/Draft:%' \
                   AND u.hidden = 0 )"
        }
    };
    // All queries below reference `v`; we keep that name by appending the
    // filter as a plain AND on the outer select. Simplest is a second CTE.
    format!("{body}, vt AS (SELECT * FROM v WHERE 1=1{win})")
}

fn totals(conn: &Connection, family: Family, year: i64, m: &mut Metrics) -> SqlResult<()> {
    let sql = format!(
        "{} SELECT COUNT(*), COUNT(DISTINCT place_id) FROM vt",
        visits_cte(family, Some(year))
    );
    let (visits, places): (i64, i64) = conn.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    m.total_visits = visits;
    m.unique_articles = places;

    let sql = format!(
        "{} SELECT \
            DATETIME(MIN(visit_us)/1000000, 'unixepoch', 'localtime'), \
            DATETIME(MAX(visit_us)/1000000, 'unixepoch', 'localtime'), \
            CAST(julianday(DATETIME(MAX(visit_us)/1000000,'unixepoch')) - \
                 julianday(DATETIME(MIN(visit_us)/1000000,'unixepoch')) AS INTEGER) \
            FROM vt",
        visits_cte(family, Some(year))
    );
    let (first, last, days): (Option<String>, Option<String>, Option<i64>) =
        conn.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    m.first_visit = first;
    m.last_visit = last;
    m.span_days = days;
    Ok(())
}

fn distributions(conn: &Connection, family: Family, year: i64, m: &mut Metrics) -> SqlResult<()> {
    let cte = visits_cte(family, Some(year));

    // Hour histogram.
    let sql = format!(
        "{} SELECT local_hour, COUNT(*) FROM vt GROUP BY local_hour ORDER BY local_hour",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    for row in rows {
        let (h, n) = row?;
        if (0..24).contains(&h) {
            m.hourly[h as usize] = n;
        }
    }
    // Busiest hour: max, first wins on a tie.
    m.busiest_hour = (0..24).max_by_key(|&i| m.hourly[i]).map(|i| i as u32);

    // Weekday histogram: %w is 0=Sunday.
    let sql = format!(
        "{} SELECT CAST(strftime('%w', visit_us/1000000, 'unixepoch', 'localtime') AS INTEGER) AS dow, \
              COUNT(*) FROM vt GROUP BY dow ORDER BY dow",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    for row in rows {
        let (d, n) = row?;
        if (0..7).contains(&d) {
            m.weekday[d as usize] = n;
        }
    }
    if let Some(i) = (0..7).max_by_key(|&i| m.weekday[i]) {
        const NAMES: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        m.busiest_weekday = Some(NAMES[i].to_string());
    }

    // Busiest single day.
    let sql = format!(
        "{} SELECT local_date, COUNT(*) AS n FROM vt GROUP BY local_date ORDER BY n DESC, local_date ASC LIMIT 1",
        cte
    );
    m.busiest_day = conn
        .query_row(&sql, [], |r| {
            Ok(DayCount {
                date: r.get(0)?,
                visits: r.get(1)?,
            })
        })
        .ok();

    Ok(())
}

fn revisit(conn: &Connection, family: Family, year: i64, m: &mut Metrics) -> SqlResult<()> {
    let cte = visits_cte(family, Some(year));
    let sql = format!(
        "{} SELECT cnt, COUNT(*) FROM (SELECT place_id, COUNT(*) AS cnt FROM vt GROUP BY place_id) \
              GROUP BY cnt ORDER BY cnt",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok(RevisitBucket {
            per_article: r.get(0)?,
            articles: r.get(1)?,
        })
    })?;
    for row in rows {
        m.revisit_buckets.push(row?);
    }
    let once = m
        .revisit_buckets
        .iter()
        .find(|b| b.per_article == 1)
        .map(|b| b.articles)
        .unwrap_or(0);
    m.one_hit_wonders = OneHit { articles: once };
    // Obsessions: the top three articles' visit counts (numbers only).
    let sql = format!(
        "{} SELECT cnt FROM (SELECT place_id, COUNT(*) AS cnt FROM vt GROUP BY place_id ORDER BY cnt DESC LIMIT 3)",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    for row in rows {
        m.obsessions.push(row?);
    }
    Ok(())
}

fn sessions(conn: &Connection, family: Family, year: i64, m: &mut Metrics) -> SqlResult<()> {
    let cte = visits_cte(family, Some(year));
    // Walk all visits in time order and cut a new session whenever the gap
    // since the previous visit exceeds SESSION_GAP_US. This is family
    // independent: Firefox's `session` column is not usable.
    let sql = format!(
        "{} SELECT visit_us, local_date FROM vt ORDER BY visit_us",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;

    let mut cur_start: Option<i64> = None;
    let mut cur_last = 0i64;
    let mut cur_date = String::new();
    let mut cur_count = 0i64;
    let mut best: Option<Session> = None;
    let mut sizes: Vec<i64> = Vec::new();

    let flush = |count: i64,
                 start: i64,
                 last: i64,
                 date: &str,
                 best: &mut Option<Session>,
                 sizes: &mut Vec<i64>| {
        if count == 0 {
            return;
        }
        sizes.push(count);
        let span = (last - start) / 60_000_000;
        // Strictly greater so an earlier equal-sized session keeps the crown.
        if best.as_ref().map(|b| count > b.visits).unwrap_or(true) {
            *best = Some(Session {
                date: date.to_string(),
                visits: count,
                span_minutes: span,
            });
        }
    };

    for row in rows {
        let (t, d) = row?;
        match cur_start {
            None => {
                cur_start = Some(t);
                cur_last = t;
                cur_date = d;
                cur_count = 1;
            }
            Some(_) => {
                if t - cur_last > SESSION_GAP_US {
                    flush(
                        cur_count,
                        cur_start.unwrap(),
                        cur_last,
                        &cur_date,
                        &mut best,
                        &mut sizes,
                    );
                    cur_start = Some(t);
                    cur_date = d;
                    cur_count = 1;
                } else {
                    cur_count += 1;
                }
                cur_last = t;
            }
        }
    }
    if let Some(start) = cur_start {
        flush(cur_count, start, cur_last, &cur_date, &mut best, &mut sizes);
    }

    m.session_count = sizes.len() as i64;
    if !sizes.is_empty() {
        sizes.sort_unstable();
        let mid = sizes.len() / 2;
        m.median_session_size = Some(if sizes.len() % 2 == 0 {
            (sizes[mid - 1] + sizes[mid]) as f64 / 2.0
        } else {
            sizes[mid] as f64
        });
    }
    m.busiest_session = best.clone();
    m.longest_session = best;
    Ok(())
}

fn wrapped(conn: &Connection, family: Family, year: i64, m: &mut Metrics) -> SqlResult<()> {
    let cte = visits_cte(family, Some(year));
    let cte_all = visits_cte(family, None);

    // Stalks: articles revisited in >= STALK_MONTHS distinct months.
    // Deliberately ALL-TIME: "you keep coming back to these across months"
    // is a longevity signal that a single-year window would weaken.
    let sql = format!(
        "{} SELECT COUNT(*) FROM ( \
              SELECT place_id, COUNT(DISTINCT strftime('%Y-%m', visit_us/1000000, 'unixepoch', 'localtime')) AS months \
              FROM vt GROUP BY place_id HAVING months >= {})",
        cte_all, STALK_MONTHS
    );
    m.stalk_count = conn.query_row(&sql, [], |r| r.get(0))?;
    // Deep dive: the day with the most *distinct* articles.
    let sql = format!(
        "{} SELECT local_date, COUNT(DISTINCT place_id) AS n FROM vt GROUP BY local_date ORDER BY n DESC, local_date ASC LIMIT 1",
        cte
    );
    m.deep_dive = conn
        .query_row(&sql, [], |r| {
            Ok(DeepDive {
                date: r.get(0)?,
                distinct_articles: r.get(1)?,
            })
        })
        .ok();

    // Lost weekend: best two-consecutive-day visit sum.
    let sql = format!(
        "{} SELECT local_date, COUNT(*) AS n FROM vt GROUP BY local_date ORDER BY local_date",
        cte
    );
    let mut stmt = conn.prepare(&sql)?;
    let days: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    let mut best: Option<LostWeekend> = None;
    for i in 0..days.len().saturating_sub(1) {
        let (d1, n1) = &days[i];
        let (_, n2) = &days[i + 1];
        let sum = n1 + n2;
        // Only count truly consecutive calendar days.
        let step = conn.query_row(
            "SELECT CAST(julianday(?2) - julianday(?1) AS INTEGER)",
            rusqlite::params![d1, days[i + 1].0],
            |r| r.get::<_, i64>(0),
        );
        if step != Ok(1) {
            continue;
        }
        if best.as_ref().map(|b| sum > b.visits).unwrap_or(true) {
            best = Some(LostWeekend {
                start_date: d1.clone(),
                visits: sum,
                days: 2,
            });
        }
    }
    m.lost_weekend = best;

    // Late night percentage.
    let sql = format!(
        "{} SELECT COUNT(*) FROM vt WHERE local_hour >= {} OR local_hour < {}",
        cte, LATE_NIGHT_FROM, LATE_NIGHT_TO
    );
    let late: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
    m.late_night = LateNight {
        visits: late,
        pct: if m.total_visits > 0 {
            late as f64 * 100.0 / m.total_visits as f64
        } else {
            0.0
        },
    };

    // Chronotype from the hourly histogram: sum four bands and take the max.
    let band = |from: usize, to: usize| -> i64 { m.hourly[from..to].iter().sum() };
    let early = band(5, 9);
    let morning = band(9, 13);
    let afternoon = band(13, 18);
    let evening = band(18, 23);
    let night = m.hourly[23] + band(0, 5);
    let bands = [
        ("night owl", night),
        ("early bird", early),
        ("midday reader", morning),
        ("afternoon reader", afternoon),
        ("evening reader", evening),
    ];
    let (kind, _) = bands
        .iter()
        .copied()
        .max_by_key(|&(_, v)| v)
        .unwrap_or(("unknown", 0));
    m.chronotype = Chronotype {
        kind: kind.to_string(),
    };

    Ok(())
}

// ---------------------------------------------------------------------------
// "Articles that interested you" — obsessions and stalks, with names.
//
// Kept separate from `Metrics` on purpose: only the top three of each carry an
// article identity, and those names appear only in the local report file.
// ---------------------------------------------------------------------------

/// SQL expression for a human-readable article name: the title if present,
/// else the slug taken from the URL after `/wiki/`.
fn name_expr(family: Family) -> &'static str {
    // Strip the language-specific site suffix Wikipedia appends to page
    // titles (English " - Wikipedia", French " — Wikipédia", and the
    // en-dash spelling some wikis use). Nested REPLACE; harmless on the
    // slug fallback which has no suffix.
    match family {
        Family::Firefox => {
            "REPLACE(REPLACE(REPLACE(COALESCE(NULLIF(p.title, ''), \
             SUBSTR(p.url, INSTR(p.url, '/wiki/') + 6)), \
             ' - Wikipedia', ''), ' — Wikipédia', ''), ' – Wikipedia', '')"
        }
        Family::Chromium => {
            "REPLACE(REPLACE(REPLACE(COALESCE(NULLIF(u.title, ''), \
             SUBSTR(u.url, INSTR(u.url, '/wiki/') + 6)), \
             ' - Wikipedia', ''), ' — Wikipédia', ''), ' – Wikipedia', '')"
        }
    }
}

pub fn analyze_interest(conn: &Connection, family: Family) -> SqlResult<Interest> {
    let year: i64 = conn.query_row(
        "SELECT CAST(strftime('%Y','now','localtime') AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    let cte = visits_cte(family, Some(year));
    let name = name_expr(family);
    // Obsessions join back to the places/urls table for the name.
    let join = match family {
        Family::Firefox => "JOIN moz_places p ON p.id = vt.place_id",
        Family::Chromium => "JOIN urls u ON u.id = vt.place_id",
    };

    // Top-3 obsessions this year by visit count.
    let sql = format!(
        "{} SELECT {name}, COUNT(*) AS n, \
            DATETIME(MIN(visit_us)/1000000, 'unixepoch', 'localtime'), \
            DATETIME(MAX(visit_us)/1000000, 'unixepoch', 'localtime'), \
            COUNT(DISTINCT strftime('%Y-%m', visit_us/1000000, 'unixepoch', 'localtime')) \
         FROM vt {join} \
         GROUP BY vt.place_id ORDER BY n DESC LIMIT 3",
        cte
    );
    let mut obsessions = Vec::new();
    {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(InterestArticle {
                name: r.get(0)?,
                visits: r.get(1)?,
                first_seen: r.get(2)?,
                last_seen: r.get(3)?,
                months: r.get(4)?,
            })
        })?;
        for row in rows {
            obsessions.push(row?);
        }
    }

    // Top-3 stalks all-time, ranked by distinct-month span then visits.
    let cte_all = visits_cte(family, None);
    let sql = format!(
        "{} SELECT {name}, COUNT(*) AS n, \
            DATETIME(MIN(visit_us)/1000000, 'unixepoch', 'localtime'), \
            DATETIME(MAX(visit_us)/1000000, 'unixepoch', 'localtime'), \
            COUNT(DISTINCT strftime('%Y-%m', visit_us/1000000, 'unixepoch', 'localtime')) AS months \
         FROM vt {join} \
         GROUP BY vt.place_id HAVING months >= 3 \
         ORDER BY months DESC, n DESC LIMIT 3",
        cte_all
    );
    let mut stalks = Vec::new();
    {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(InterestArticle {
                name: r.get(0)?,
                visits: r.get(1)?,
                first_seen: r.get(2)?,
                last_seen: r.get(3)?,
                months: r.get(4)?,
            })
        })?;
        for row in rows {
            stalks.push(row?);
        }
    }

    Ok(Interest { obsessions, stalks })
}

/// Top N most-visited articles this year, as names for the HTML
/// constellation background. LOCAL REPORT ONLY (names).
pub fn analyze_top_articles(conn: &Connection, family: Family, n: usize) -> SqlResult<Vec<String>> {
    let year: i64 = conn.query_row(
        "SELECT CAST(strftime('%Y','now','localtime') AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    let cte = visits_cte(family, Some(year));
    let name = name_expr(family);
    let join = match family {
        Family::Firefox => "JOIN moz_places p ON p.id = vt.place_id",
        Family::Chromium => "JOIN urls u ON u.id = vt.place_id",
    };
    let sql = format!(
        "{} SELECT {name}, COUNT(*) AS n FROM vt {join} \
         GROUP BY vt.place_id ORDER BY n DESC LIMIT {}",
        cte, n
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    // Pad to at least 8 so the constellation has enough nodes even in a
    // sparse year, using generic placeholders.
    while out.len() < 8 {
        out.push("Wikipedia".to_string());
    }
    Ok(out)
}
