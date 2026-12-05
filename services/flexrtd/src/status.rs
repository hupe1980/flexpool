//! The status page, server-rendered and refreshing itself every five seconds, and the manual-setpoint
//! page, which does not refresh so nothing typed is lost. No script; German and
//! English. It is what an operator on the core's host reads while the TSO is on the phone, so the
//! one thing to do comes first. Every value is per technical unit (033-afrr-loop/SR-008) and every
//! text is escaped.

use std::fmt::Write as _;

use flexpool_rt::{Band, Mode};
use time::OffsetDateTime;

use crate::archive::mw;
use crate::core::{GroupStatus, Status, ids};

/// The page's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// German.
    De,
    /// English.
    En,
}

impl Lang {
    /// From `?lang=` or `Accept-Language`.
    #[must_use]
    pub fn pick(query: Option<&str>, accept: Option<&str>) -> Self {
        match query {
            Some("en") => Self::En,
            Some("de") => Self::De,
            _ if accept.is_some_and(|a| a.trim_start().starts_with("en")) => Self::En,
            _ => Self::De,
        }
    }

    /// `de` or `en`.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::De => "de",
            Self::En => "en",
        }
    }

    const fn t(self, de: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::De => de,
            Self::En => en,
        }
    }
}

/// HTML-escaped text.
#[must_use]
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn berlin(t: i64, with_date: bool) -> String {
    let Ok(i) = OffsetDateTime::from_unix_timestamp(t) else {
        return String::new();
    };
    let b = flexpool_core::calendar::to_berlin(i);
    if with_date {
        format!(
            "{:02}.{:02}.{} {:02}:{:02}:{:02}",
            b.day(),
            u8::from(b.month()),
            b.year(),
            b.hour(),
            b.minute(),
            b.second()
        )
    } else {
        format!("{:02}:{:02}:{:02}", b.hour(), b.minute(), b.second())
    }
}

fn mode_text(mode: Mode, l: Lang) -> &'static str {
    match mode {
        Mode::NoPlan => l.t("ohne Plan", "no plan"),
        Mode::Off => l.t("keine Vorhaltung", "no reserve held"),
        Mode::Following => l.t("folgt dem ÜNB", "following the TSO"),
        Mode::SetpointLost => l.t("Sollwert fehlt", "setpoint lost"),
        Mode::Manual => l.t("manueller Sollwert", "manual setpoint"),
    }
}

const fn mode_class(mode: Mode) -> &'static str {
    match mode {
        Mode::NoPlan => "bad",
        Mode::Off => "idle",
        Mode::Following => "ok",
        Mode::SetpointLost => "bad",
        Mode::Manual => "warn",
    }
}

/// Net energy, MWh with three decimals, injection positive, in the page's language.
fn mwh_text(pos_wh: u64, neg_wh: u64, l: Lang) -> String {
    let net = i64::try_from(pos_wh).unwrap_or(i64::MAX) - i64::try_from(neg_wh).unwrap_or(i64::MAX);
    // Wh to whole kWh, then kWh as MWh with three decimals.
    let kwh = (net + net.signum() * 500) / 1000;
    let s = mw(kwh);
    let s = if net < 0 {
        s.replacen('-', "−", 1)
    } else {
        s
    };
    if l == Lang::De {
        s.replace('.', ",")
    } else {
        s
    }
}

fn mw_text(kw: Option<i64>, l: Lang) -> String {
    kw.map_or_else(
        || "–".to_owned(),
        |v| {
            let s = mw(v);
            if l == Lang::De {
                s.replace('.', ",")
            } else {
                s
            }
        },
    )
}

/// An SVG of the last seconds: the corridor shaded, the setpoint dashed, the reserve solid.
fn chart(g: &GroupStatus, l: Lang) -> String {
    let (w, h) = (600.0_f64, 120.0_f64);
    let n = g.recent.len();
    if n < 2 {
        return String::new();
    }
    let mut lo = 0_i64;
    let mut hi = 0_i64;
    for r in &g.recent {
        lo = lo.min(r.low_kw).min(r.reserve_kw.unwrap_or(0));
        hi = hi.max(r.high_kw).max(r.reserve_kw.unwrap_or(0));
    }
    let span = ((hi - lo).max(1000)) as f64 * 1.1;
    let mid = (hi + lo) as f64 / 2.0;
    let x = |i: usize| i as f64 * w / (n - 1) as f64;
    let y = |kw: i64| h / 2.0 - (kw as f64 - mid) / span * h;
    let mut band = String::new();
    for (i, r) in g.recent.iter().enumerate() {
        let _ = write!(band, "{:.1},{:.1} ", x(i), y(r.high_kw));
    }
    for (i, r) in g.recent.iter().enumerate().rev() {
        let _ = write!(band, "{:.1},{:.1} ", x(i), y(r.low_kw));
    }
    let line = |f: &dyn Fn(&crate::core::Recent) -> Option<i64>| {
        let mut d = String::new();
        let mut pen = false;
        for (i, r) in g.recent.iter().enumerate() {
            match f(r) {
                Some(v) => {
                    let _ = write!(d, "{}{:.1},{:.1} ", if pen { "L" } else { "M" }, x(i), y(v));
                    pen = true;
                }
                None => pen = false,
            }
        }
        d
    };
    let set = line(&|r| Some(r.setpoint_kw));
    let res = line(&|r| r.reserve_kw);
    let mut outside = String::new();
    for (i, r) in g.recent.iter().enumerate() {
        if r.band == Some(Band::Outside) {
            let _ = write!(
                outside,
                r#"<rect x="{:.1}" y="0" width="{:.1}" height="{h}" class="out"/>"#,
                x(i),
                (w / n as f64).max(1.0)
            );
        }
    }
    let zero = y(0);
    let label = l.t(
        "Letzte 15 Minuten: Korridor (Fläche), Sollwert (gestrichelt), Ist-Regelleistung (Linie)",
        "Last 15 minutes: corridor (area), setpoint (dashed), actual reserve (line)",
    );
    format!(
        r#"<svg viewBox="0 0 {w} {h}" role="img" aria-label="{label}" class="chart" preserveAspectRatio="none">{outside}<line x1="0" x2="{w}" y1="{zero:.1}" y2="{zero:.1}" class="zero"/><polygon points="{band}" class="band"/><path d="{set}" class="set"/><path d="{res}" class="res"/></svg>"#
    )
}

fn group(out: &mut String, g: &GroupStatus, l: Lang) {
    let last = g.last.as_ref();
    let _ = write!(
        out,
        r#"<section class="group" aria-labelledby="g-{id}"><header><h2 id="g-{id}">{name}</h2><span class="chip {cls}">{mode}</span><span class="since">{seit} {since}</span></header>"#,
        id = esc(&g.id),
        name = esc(&g.name),
        cls = mode_class(g.mode),
        mode = mode_text(g.mode, l),
        seit = l.t("seit", "since"),
        since = berlin(g.since, false),
    );
    if matches!(g.mode, Mode::SetpointLost | Mode::Manual) {
        let _ = write!(
            out,
            r#"<div class="alert" role="alert"><strong>{head}</strong> {body}</div>"#,
            head = l.t("ÜNB anrufen.", "Call the TSO."),
            body = if g.mode == Mode::Manual {
                l.t(
                    "Der manuelle Sollwert gilt, bis der Sollwert des ÜNB zurück ist oder Sie ihn beenden.",
                    "The manual setpoint holds until the TSO's setpoint is back or you end it.",
                )
            } else {
                l.t(
                    "Kein Sollwert seit mehr als dem Timeout: die Regelleistung fährt auf 0 MW. Auf Anweisung des ÜNB einen manuellen Sollwert setzen (PQ-Bedingungen 3.2.1).",
                    "No setpoint for longer than the timeout: the reserve ramps to 0 MW. Set a manual setpoint on the TSO's instruction (PQ conditions 3.2.1).",
                )
            }
        );
    }
    let cell = |label: &str, v: String| format!("<div><dt>{label}</dt><dd>{v} MW</dd></div>");
    out.push_str("<dl class=\"nums\">");
    if let Some(r) = last {
        out.push_str(&cell(
            l.t("Ziel ÜNB", "TSO target"),
            mw_text(r.target_kw, l),
        ));
        out.push_str(&cell(
            l.t("Sollwert", "Setpoint"),
            mw_text(Some(r.setpoint_kw), l),
        ));
        out.push_str(&cell(
            l.t("Ist-Regelleistung", "Actual reserve"),
            mw_text(r.reserve_kw, l),
        ));
        out.push_str(&cell(
            l.t("Korridor", "Corridor"),
            format!(
                "{} … {}",
                mw_text(Some(r.low_kw), l),
                mw_text(Some(r.high_kw), l)
            ),
        ));
        out.push_str(&cell(
            l.t("Vorhaltung", "Held"),
            format!(
                "+{} / −{}",
                mw_text(Some(r.afrr_pos_kw), l),
                mw_text(Some(r.afrr_neg_kw), l)
            ),
        ));
        out.push_str(&cell(
            l.t("Arbeitspunkt", "Operating point"),
            mw_text(Some(r.operating_kw), l),
        ));
    }
    out.push_str("</dl>");
    out.push_str(&chart(g, l));
    if let Some(q) = &g.quarter {
        let _ = write!(
            out,
            r#"<p class="quarter {cls}">{label} {start}: {verdict} — {a} / {n} s {erlaubt}, {o} {aussen}</p>"#,
            cls = if q.passed { "ok" } else { "bad" },
            label = l.t("Viertelstunde", "Quarter"),
            start = berlin(q.start, false),
            verdict = if q.passed {
                l.t("bestanden", "passed")
            } else {
                l.t("verfehlt", "failed")
            },
            a = q.allowed,
            n = q.seconds,
            erlaubt = l.t("im erlaubten Band", "in the allowed band"),
            o = q.outside,
            aussen = l.t("außerhalb", "outside"),
        );
        // The quarter's aFRR energy (035-afrr-energy): what the TSO books is the accepted part.
        if q.requested_pos_wh + q.requested_neg_wh > 0 {
            let _ = write!(
                out,
                r#"<p class="quarter energy">{} {} MWh · {} {} · {} {}</p>"#,
                l.t("aFRR-Arbeit angefordert", "aFRR energy requested"),
                mwh_text(q.requested_pos_wh, q.requested_neg_wh, l),
                l.t("erbracht", "delivered"),
                mwh_text(q.delivered_pos_wh, q.delivered_neg_wh, l),
                l.t("anerkannt", "accepted"),
                mwh_text(q.accepted_pos_wh, q.accepted_neg_wh, l),
            );
        }
    }
    if let Some(r) = last
        && !g.units.is_empty()
    {
        let _ = write!(
            out,
            "<table><caption>{}</caption><thead><tr><th scope=\"col\">{}</th><th scope=\"col\">MW</th></tr></thead><tbody>",
            l.t("Technische Einheiten", "Technical units"),
            l.t("Einheit", "Unit")
        );
        for (u, kw) in g.units.iter().zip(&r.units_kw) {
            let _ = write!(
                out,
                "<tr><th scope=\"row\">{}</th><td>{}</td></tr>",
                esc(u),
                mw_text(*kw, l)
            );
        }
        out.push_str("</tbody></table>");
    }
    if let Some(m) = &g.manual {
        let _ = write!(
            out,
            r#"<p class="manual">{label}: <strong>{v} MW</strong> — {who}, {at}: „{why}“</p><form method="post" action="/manual/end?lang={lc}"><input type="hidden" name="group" value="{id}"><button>{end}</button></form>"#,
            label = l.t("Manueller Sollwert", "Manual setpoint"),
            v = mw_text(Some(m.kw), l),
            who = esc(&m.by),
            at = berlin(m.since, false),
            why = esc(&m.reason),
            lc = l.code(),
            id = esc(&g.id),
            end = l.t("Manuellen Sollwert beenden", "End the manual setpoint"),
        );
    }
    if g.mode == Mode::SetpointLost || g.mode == Mode::Manual {
        let _ = write!(
            out,
            r#"<p><a class="button" href="/manual?group={gid}&amp;lang={lc}">{set}</a></p>"#,
            gid = esc(&encode(&g.id)),
            lc = l.code(),
            set = if g.mode == Mode::Manual {
                l.t("Manuellen Sollwert ändern", "Change the manual setpoint")
            } else {
                l.t("Manuellen Sollwert setzen", "Set a manual setpoint")
            },
        );
    }
    out.push_str("</section>");
}

const STYLE: &str = r"
:root{color-scheme:light dark;--fg:#1b1f24;--mute:#5b6470;--bg:#fafbfc;--card:#fff;--line:#d9dee4;--ok:#1a7f37;--warn:#9a6700;--bad:#cf222e;--band:#1f6feb22;--set:#57606a;--res:#1f6feb}
@media (prefers-color-scheme:dark){:root{--fg:#e6edf3;--mute:#9da7b3;--bg:#0d1117;--card:#161b22;--line:#30363d;--ok:#3fb950;--warn:#d29922;--bad:#f85149;--band:#388bfd33;--set:#8b949e;--res:#58a6ff}}
*{box-sizing:border-box}body{margin:0;font:15px/1.45 system-ui,sans-serif;color:var(--fg);background:var(--bg)}
main{max-width:980px;margin:0 auto;padding:16px}
.top{display:flex;flex-wrap:wrap;gap:8px 16px;align-items:baseline;border-bottom:1px solid var(--line);padding-bottom:8px}
.top h1{font-size:20px;margin:0}.clock{font-variant-numeric:tabular-nums;font-size:18px}
.role{border-radius:4px;padding:0 6px;font-size:12px;font-weight:600;border:1px solid}.role.lead{color:var(--ok)}.role.standby{color:var(--mute)}.role.thin{color:var(--warn)}
.sandbox{border:1px solid var(--warn);color:var(--warn);border-radius:4px;padding:0 6px;font-size:12px;font-weight:600}
.plane{margin:10px 0;color:var(--mute)}.plane.bad{color:var(--bad)}.plane.warn{color:var(--warn)}
.group{background:var(--card);border:1px solid var(--line);border-radius:8px;padding:12px 14px;margin:12px 0}
.group header{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.group h2{font-size:17px;margin:0}
.chip{border-radius:999px;padding:1px 10px;font-size:13px;font-weight:600;border:1px solid}
.chip.ok{color:var(--ok)}.chip.warn{color:var(--warn)}.chip.bad{color:var(--bad)}.chip.idle{color:var(--mute)}
.since{color:var(--mute);font-size:13px}
.alert{border-left:4px solid var(--bad);padding:8px 10px;margin:10px 0;background:color-mix(in srgb,var(--bad) 10%,transparent)}
.nums{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:6px 12px;margin:10px 0}
.nums dt{color:var(--mute);font-size:12px}.nums dd{margin:0;font-variant-numeric:tabular-nums;font-size:17px}
.chart{width:100%;height:120px;display:block}.chart .band{fill:var(--band)}.chart .set{fill:none;stroke:var(--set);stroke-dasharray:4 3;stroke-width:1.5;vector-effect:non-scaling-stroke}
.chart .res{fill:none;stroke:var(--res);stroke-width:2;vector-effect:non-scaling-stroke}.chart .zero{stroke:var(--line);vector-effect:non-scaling-stroke}.chart .out{fill:color-mix(in srgb,var(--bad) 25%,transparent)}
.quarter.ok{color:var(--ok)}.quarter.bad{color:var(--bad)}
table{border-collapse:collapse;margin:8px 0}caption{text-align:left;color:var(--mute);font-size:12px}th,td{padding:2px 12px 2px 0;text-align:left;font-variant-numeric:tabular-nums}
form{display:flex;flex-wrap:wrap;gap:8px;align-items:end;margin:8px 0}label{display:flex;flex-direction:column;font-size:13px;color:var(--mute)}label.wide{flex:1 1 28ch}label.wide input{width:100%}
.top h1 a{color:inherit;text-decoration:none}
input{font:inherit;padding:6px 8px;border:1px solid var(--line);border-radius:6px;background:var(--bg);color:var(--fg);min-width:12ch}
.button,button{font:inherit;text-decoration:none;display:inline-block;padding:6px 12px;border-radius:6px;border:1px solid var(--line);background:var(--fg);color:var(--bg);cursor:pointer}
.err{border-left:4px solid var(--bad);padding:6px 10px}
.wait{border-left:4px solid var(--res);padding:8px 10px;margin:10px 0;background:color-mix(in srgb,var(--res) 8%,transparent)}
ol.events{list-style:none;padding:0;margin:0}ol.events li{padding:3px 0;border-bottom:1px solid var(--line)}ol.events time{font-variant-numeric:tabular-nums;color:var(--mute);margin-right:8px}
footer{margin-top:16px;color:var(--mute);font-size:12px;word-break:break-all}
a{color:var(--res)}
";

/// A URL query component, percent-encoded.
#[must_use]
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The document head and the top bar. `refresh` is the page to reload every five seconds, if any;
/// `other` is this page in the other language.
fn head(out: &mut String, s: &Status, l: Lang, refresh: Option<&str>, title: &str, other: &str) {
    let refresh = refresh.map_or_else(String::new, |to| {
        format!(r#"<meta http-equiv="refresh" content="5;url={}">"#, esc(to))
    });
    let _ = write!(
        out,
        r#"<!doctype html><html lang="{lc}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">{refresh}<title>{core} · {title}</title><style>{STYLE}</style></head><body><main><div class="top"><h1><a href="/?lang={lc}">{core}</a> · {title}</h1><span class="clock" aria-label="{clock_label}">{clock}</span>{role}<span class="sandbox">SANDBOX</span><a href="{other}" hreflang="{other_lc}">{other_name}</a></div>"#,
        lc = l.code(),
        core = esc(&s.core),
        title = esc(title),
        clock_label = l.t(
            "Uhr des Kerns, Europe/Berlin",
            "The core's clock, Europe/Berlin"
        ),
        clock = berlin(s.t, true),
        role = role(s, l),
        other = esc(other),
        other_lc = if l == Lang::De { "en" } else { "de" },
        other_name = if l == Lang::De { "English" } else { "Deutsch" },
    );
}

/// Which node this is and whether it leads (034-rt-failover/SR-005). A lone core that leads says
/// nothing: there is no one to tell it apart from.
fn role(s: &Status, l: Lang) -> String {
    if s.voters <= 1 && s.leading {
        return String::new();
    }
    let node = format!("{} {}/{}", l.t("Knoten", "Node"), s.node, s.voters);
    if s.leading {
        let lost = s.voters - s.reachable.unwrap_or(s.voters).min(s.voters);
        if lost > 0 {
            // A bare majority: one more loss and no node leads.
            return format!(
                r#"<span class="role thin">{node} · {}, {lost} {}</span>"#,
                l.t("führt", "leads"),
                l.t("nicht erreichbar: keine Reserve", "out of reach: no spare")
            );
        }
        format!(
            r#"<span class="role lead">{node} · {}</span>"#,
            l.t("führt", "leads")
        )
    } else {
        let who = s.leader.map_or_else(
            || l.t("kein Knoten führt", "no node leads").to_owned(),
            |n| format!("{} {n} {}", l.t("Knoten", "node"), l.t("führt", "leads")),
        );
        format!(
            r#"<span class="role standby">{node} · {}, {who}</span>"#,
            l.t("Bereitschaft", "standby")
        )
    }
}

const fn other(l: Lang) -> &'static str {
    match l {
        Lang::De => "en",
        Lang::En => "de",
    }
}

/// The status page; it reloads itself every five seconds, dropping `error`.
#[must_use]
pub fn page(s: &Status, l: Lang, error: Option<&str>) -> String {
    let mut out = String::with_capacity(16 * 1024);
    head(
        &mut out,
        s,
        l,
        Some(&format!("/?lang={}", l.code())),
        l.t("Echtzeitkern", "Real-time core"),
        &format!("/?lang={}", other(l)),
    );
    if let Some(e) = error {
        let _ = write!(
            out,
            r#"<p class="err" role="alert">{}</p>"#,
            refusal(e, l, None)
        );
    }
    if !s.group.is_empty() && s.group != s.configured {
        let _ = write!(
            out,
            r#"<p class="plane warn">{} {}; {} {}. {}</p>"#,
            l.t("cluster.peers nennt", "cluster.peers names"),
            ids(&s.configured),
            l.t("die Gruppe hat", "the group's voters are"),
            ids(&s.group),
            if s.leading {
                l.t(
                    "Dieser Knoten ändert die Gruppe; neue Knoten holen erst auf.",
                    "This node is changing the group; new nodes catch up first.",
                )
            } else {
                l.t(
                    "Ändert der führende Knoten sie nicht, nennt seine Konfiguration andere Knoten.",
                    "If the leading node does not change it, its configuration names other nodes.",
                )
            }
        );
    }
    // The planning plane.
    let until = s.plans.iter().map(|p| p.valid_until).max();
    let valid = until.map_or_else(
        || l.t("kein Plan gehalten", "no plan held").to_owned(),
        |u| {
            format!(
                "{} {}",
                l.t("Plan gültig bis", "plan valid until"),
                berlin(u, true)
            )
        },
    );
    match &s.planning_trouble {
        Some((since, why)) => {
            let _ = write!(
                out,
                r#"<p class="plane bad">{} {} ({}) — {}. {}</p>"#,
                l.t(
                    "Planungsebene nicht erreichbar seit",
                    "Planning plane unreachable since"
                ),
                berlin(*since, false),
                esc(why),
                valid,
                l.t(
                    "Der Kern liefert nach dem gehaltenen Plan weiter.",
                    "The core keeps delivering on the held plan."
                ),
            );
        }
        None => {
            let _ = write!(
                out,
                r#"<p class="plane">{} {} — {}</p>"#,
                l.t(
                    "Planungsebene zuletzt erreicht",
                    "Planning plane last reached"
                ),
                s.planning_contact
                    .map_or_else(|| "–".to_owned(), |t| berlin(t, false)),
                valid,
            );
        }
    }
    if s.plans.is_empty() {
        let _ = write!(
            out,
            r#"<div class="wait" role="status"><strong>{}</strong> {}</div>"#,
            l.t("Wartet auf den ersten Plan.", "Waiting for the first plan."),
            l.t(
                "Die Uhr des Kerns steht, bis er einen hält. In flexpoold im Buch die Regelleistungsgebote freigeben und vorspulen, bis die aFRR-Ergebnisse da sind; der Kern holt den Plan binnen zehn Sekunden ab.",
                "The core's clock stands still until it holds one. In flexpoold, release the balancing bids in Book and step on until the aFRR results are in; the core fetches the plan within ten seconds.",
            ),
        );
    }
    if let Some((t, why)) = &s.last_refusal {
        let _ = write!(
            out,
            r#"<p class="plane bad">{} {}: {}</p>"#,
            l.t("Plan abgelehnt um", "Plan refused at"),
            berlin(*t, false),
            esc(why)
        );
    }
    for g in &s.groups {
        group(&mut out, g, l);
    }
    let _ = write!(
        out,
        "<h2>{}</h2><ol class=\"events\">",
        l.t("Ereignisse", "Events")
    );
    for e in &s.events {
        let _ = write!(
            out,
            r#"<li><time>{}</time>{}{}</li>"#,
            berlin(e.t, false),
            e.group
                .as_deref()
                .map(|g| format!("{}: ", esc(g)))
                .unwrap_or_default(),
            esc(&e.text)
        );
    }
    let _ = write!(
        out,
        r#"</ol><footer>{journal} {n} · {head}<br>{timeout} {to} s · <a href="/status.json">status.json</a></footer></main></body></html>"#,
        journal = l.t("Journal: Einträge", "Journal: records"),
        n = s.journal_records,
        head = esc(&s.journal_head),
        timeout = l.t("Sollwert-Timeout", "Setpoint timeout"),
        to = s.timeout_s,
    );
    out
}

/// Why a manual setpoint was not taken, from its code, in the page's language; `held` names the
/// bounds. A code the core does not send is never echoed: the page says only that it was refused.
fn refusal(code: &str, l: Lang, held: Option<(i64, i64)>) -> String {
    match code {
        "no-reason" => l
            .t(
                "Ein Grund fehlt: wessen Anweisung, wann.",
                "A reason is required: whose instruction, when.",
            )
            .to_owned(),
        "reason-too-long" => l
            .t(
                "Der Grund ist länger als 500 Zeichen.",
                "The reason is longer than 500 characters.",
            )
            .to_owned(),
        "not-mw" => l
            .t(
                "Keine Zahl in MW, z. B. −12,5.",
                "Not a number of MW, e.g. −12.5.",
            )
            .to_owned(),
        "unknown-group" => l
            .t("Unbekannte Regelreservegruppe.", "Unknown reserve group.")
            .to_owned(),
        "tso-present" => l
            .t(
                "Der Sollwert des ÜNB ist da und hat Vorrang.",
                "The TSO's setpoint is present and has precedence.",
            )
            .to_owned(),
        "no-award" => l
            .t(
                "Jetzt wird keine Reserve gehalten.",
                "No reserve is held now.",
            )
            .to_owned(),
        "none-set" => l
            .t(
                "Es ist kein manueller Sollwert gesetzt.",
                "No manual setpoint is set.",
            )
            .to_owned(),
        "beyond-award" => match held {
            Some((pos, neg)) => format!(
                "{} −{} … +{} MW.",
                l.t(
                    "Mehr als die jetzt gehaltene Reserve: höchstens",
                    "Beyond the reserve held now: at most"
                ),
                mw_text(Some(neg), l),
                mw_text(Some(pos), l)
            ),
            None => l
                .t(
                    "Mehr als die jetzt gehaltene Reserve.",
                    "Beyond the reserve held now.",
                )
                .to_owned(),
        },
        "standby" => l
            .t(
                "Dieser Knoten steht bereit: den Sollwert nimmt der führende Knoten.",
                "This node stands by: the leading node takes the setpoint.",
            )
            .to_owned(),
        "not-journaled" => l
            .t(
                "Nicht im Journal: der führende Knoten hat gewechselt. Bitte noch einmal, auf dem führenden Knoten.",
                "Not journaled: the leading node changed. Please try again, on the leading node.",
            )
            .to_owned(),
        _ => l.t("Abgelehnt.", "Refused.").to_owned(),
    }
}

/// What the manual-setpoint form was given, to show again after a refusal.
#[derive(Debug, Clone, Default)]
pub struct Draft<'a> {
    /// Reserve, MW, as typed.
    pub mw: &'a str,
    /// The TSO's instruction, as typed.
    pub reason: &'a str,
    /// Why it was refused.
    pub error: Option<&'a str>,
}

/// The manual-setpoint page for `group`: no refresh, so nothing typed is lost while the TSO is
/// on the phone. `None` when the core does not know the group.
#[must_use]
pub fn manual_page(s: &Status, group_id: &str, l: Lang, draft: &Draft<'_>) -> Option<String> {
    let g = s.groups.iter().find(|g| g.id == group_id)?;
    let q = format!("group={}", encode(&g.id));
    let mut out = String::with_capacity(8 * 1024);
    head(
        &mut out,
        s,
        l,
        None,
        l.t("Manueller Sollwert", "Manual setpoint"),
        &format!("/manual?{q}&lang={}", other(l)),
    );
    let _ = write!(
        out,
        r#"<section class="group"><header><h2>{name}</h2><span class="chip {cls}">{mode}</span></header>"#,
        name = esc(&g.name),
        cls = mode_class(g.mode),
        mode = mode_text(g.mode, l),
    );
    if let Some(e) = draft.error {
        let _ = write!(
            out,
            r#"<p class="err" role="alert"><strong>{}</strong> {}</p>"#,
            l.t("Abgelehnt:", "Refused:"),
            refusal(
                e,
                l,
                g.last.as_ref().map(|r| (r.afrr_pos_kw, r.afrr_neg_kw))
            )
        );
    }
    if !s.leading {
        let _ = write!(
            out,
            r#"<p class="wait" role="status">{} {}</p><p><a href="/?lang={lc}">{back}</a></p></section></main></body></html>"#,
            l.t(
                "Dieser Knoten steht bereit und nimmt keinen manuellen Sollwert.",
                "This node stands by and takes no manual setpoint."
            ),
            s.leader.map_or_else(
                || l.t("Gerade führt kein Knoten.", "No node leads right now.")
                    .to_owned(),
                |n| format!(
                    "{} {n}.",
                    l.t(
                        "Setzen Sie ihn auf der Seite von Knoten",
                        "Set it on the page of node"
                    )
                ),
            ),
            lc = l.code(),
            back = l.t("Zurück", "Back"),
        );
        return Some(out);
    }
    let held = g.last.as_ref().map(|r| (r.afrr_pos_kw, r.afrr_neg_kw));
    let _ = write!(
        out,
        "<p>{}</p>",
        match g.mode {
            Mode::SetpointLost | Mode::Manual => l.t(
                "Nur auf Anweisung des ÜNB (PQ-Bedingungen 3.2.1). Der Sollwert gilt, bis der Sollwert des ÜNB zurückkommt oder Sie ihn beenden; der ÜNB hat immer Vorrang.",
                "Only on the TSO's instruction (PQ conditions 3.2.1). It holds until the TSO's setpoint returns or you end it; the TSO always has precedence.",
            ),
            _ => l.t(
                "Der Sollwert des ÜNB ist da: ein manueller Sollwert wird jetzt abgelehnt.",
                "The TSO's setpoint is present: a manual setpoint is refused now.",
            ),
        }
    );
    if let Some((pos, neg)) = held {
        let _ = write!(
            out,
            r#"<p class="plane">{} <strong>−{} … +{} MW</strong></p>"#,
            l.t("Jetzt gehalten:", "Held now:"),
            mw_text(Some(neg), l),
            mw_text(Some(pos), l),
        );
    }
    let _ = write!(
        out,
        r#"<form method="post" action="/manual?lang={lc}" class="set-manual"><input type="hidden" name="group" value="{id}"><label>{mwl} <input name="mw" value="{mw}" inputmode="decimal" required autofocus autocomplete="off" pattern="[+\-−]?[0-9]+([.,][0-9]{{1,3}})?"></label><label class="wide">{rl} <input name="reason" value="{why}" required maxlength="500" autocomplete="off" placeholder="{ph}"></label><button>{set}</button><a href="/?lang={lc}">{cancel}</a></form></section></main></body></html>"#,
        lc = l.code(),
        id = esc(&g.id),
        mwl = l.t("Regelleistung, MW (+ Abgabe)", "Reserve, MW (+ injection)"),
        mw = esc(draft.mw),
        rl = l.t(
            "Anweisung des ÜNB: wer, wann",
            "The TSO's instruction: who, when"
        ),
        why = esc(draft.reason),
        ph = l.t(
            "z. B. ÜNB telefonisch, 20:11, Herr …",
            "e.g. TSO by phone, 20:11, Mr …"
        ),
        set = l.t("Manuellen Sollwert setzen", "Set the manual setpoint"),
        cancel = l.t("Abbrechen", "Cancel"),
    );
    Some(out)
}
