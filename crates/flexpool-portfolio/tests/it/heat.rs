//! 047: the heat site file and its demand file.

use flexpool_core::BusinessDay;
use flexpool_portfolio::heat::{Demand, Unit, parse_site};
use time::macros::date;

const SITE: &str = r#"
id     = "nahwaerme-nord"
name   = "Nahwärme Nord"
demand = "nahwaerme-nord.csv"

[chp]
electric_mw      = 2.0
heat_mw          = 2.2
fuel_mw          = 4.8
fuel_eur_per_mwh = 45.0

[tank]
energy_mwh           = 12.0
loss_percent_per_day = 2.0
start_mwh            = 6.0

[boiler]
heat_mw     = 4.0
eur_per_mwh = 60.0
"#;

#[test]
fn the_example_site_reads() {
    let site = parse_site(SITE).unwrap();
    assert_eq!(site.name, "Nahwärme Nord");
    assert!(matches!(site.unit, Unit::Chp { heat_mw, .. } if (heat_mw - 2.2).abs() < 1e-12));
    assert_eq!(site.boiler, Some((4.0, 60.0)));
    let shipped = include_str!("../../../../examples/heat/nahwaerme-nord.toml");
    parse_site(shipped).unwrap();
}

/// 047-heat-site/SR-002, SC-004: each mistake is refused with its line and field.
#[test]
fn sr_002_a_wrong_site_names_line_and_field() {
    for (from, to, line, field) in [
        (
            "fuel_mw          = 4.8",
            "fuel_mw          = 3.0",
            9,
            "chp.fuel_mw",
        ),
        (
            "start_mwh            = 6.0",
            "start_mwh            = 13.0",
            15,
            "tank.start_mwh",
        ),
        (
            "heat_mw     = 4.0",
            "heat_mw     = -1.0",
            18,
            "boiler.heat_mw",
        ),
        (
            "fuel_eur_per_mwh = 45.0",
            "fuel_eur_per_mwh = nan",
            10,
            "chp.fuel_eur_per_mwh",
        ),
        (
            "id     = \"nahwaerme-nord\"",
            "id     = \"Nahwärme\"",
            2,
            "id",
        ),
        (
            "demand = \"nahwaerme-nord.csv\"",
            "demand = \"demand.txt\"",
            4,
            "demand",
        ),
    ] {
        let text = SITE.replace(from, to);
        let problems = parse_site(&text).unwrap_err();
        assert_eq!(problems.len(), 1, "{field}: {problems:?}");
        assert_eq!(
            (problems[0].line, problems[0].field.as_deref()),
            (line, Some(field)),
            "{}",
            problems[0]
        );
    }
    let unknown = parse_site(&SITE.replace("[tank]", "[tank]\nvolume_m3 = 300")).unwrap_err();
    assert!(
        unknown[0].message.contains("volume_m3") && unknown[0].line == 13,
        "{unknown:?}"
    );
    let pump = SITE.replace(
        "[chp]\nelectric_mw      = 2.0\nheat_mw          = 2.2\nfuel_mw          = 4.8\nfuel_eur_per_mwh = 45.0",
        "[heat_pump]\nelectric_mw = 1.0\ncop = 0",
    );
    let p = parse_site(&pump).unwrap_err();
    let cop_line = 1 + pump[..pump.find("cop = 0").unwrap()].matches('\n').count();
    assert_eq!(
        (p[0].line, p[0].field.as_deref()),
        (cop_line, Some("heat_pump.cop")),
        "{p:?}"
    );
    let both = format!("{SITE}\n[heat_pump]\nelectric_mw = 1.0\ncop = 3.0\n");
    assert!(
        parse_site(&both).unwrap_err()[0]
            .message
            .contains("one unit")
    );
}

fn hourly(days: u32) -> String {
    let mut csv = String::from("start_utc,heat_mw\n");
    let start = time::macros::datetime!(2025-09-30 22:00 UTC);
    for h in 0..days * 24 {
        let t = start + time::Duration::hours(i64::from(h));
        csv.push_str(&format!(
            "{},{}\n",
            t.format(&time::format_description::well_known::Rfc3339)
                .unwrap(),
            1.0 + f64::from(h % 24) / 10.0
        ));
    }
    csv
}

/// US3 scenario 3: an hourly value stands for its four quarter-hours.
#[test]
fn hourly_demand_on_a_quarter_hour_day() {
    let d = Demand::parse(&hourly(3)).unwrap();
    assert_eq!(d.step_minutes(), 60);
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let q = d.day(&day, 15).unwrap();
    assert_eq!(q.heat_mw.len(), 96);
    assert!(q.heat_mw[..4].iter().all(|v| (*v - 1.0).abs() < 1e-12));
    assert!((q.heat_mw[4] - 1.1).abs() < 1e-12);
    assert_eq!(q.cop, None);
    assert_eq!(d.day(&day, 60).unwrap().heat_mw.len(), 24);
}

/// 047-heat-site/SR-002: a gap, a duplicate, an odd step and a bad value are refused.
#[test]
fn sr_002_a_wrong_demand_is_refused() {
    let csv = hourly(3);
    let gap: String = csv
        .lines()
        .filter(|l| !l.starts_with("2025-10-02T05:00"))
        .map(|l| format!("{l}\n"))
        .collect();
    let d = Demand::parse(&gap).unwrap();
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let e = d.day(&day, 15).unwrap_err();
    assert!(e.message.contains("2025-10-02T05:00:00Z"), "{e}");
    let dup = format!("{csv}2025-10-01T05:00:00Z,1.0\n");
    let p = Demand::parse(&dup).unwrap_err();
    assert!(p[0].message.contains("duplicate"), "{p:?}");
    let odd = "start_utc,heat_mw\n2025-10-01T00:00:00Z,1\n2025-10-01T00:30:00Z,1\n";
    assert!(
        Demand::parse(odd).unwrap_err()[0]
            .message
            .contains("30 minutes")
    );
    let bad = "start_utc,heat_mw,cop\n2025-10-01T00:00:00Z,1,0.5\n";
    let p = Demand::parse(bad).unwrap_err();
    assert_eq!(
        (p[0].line, p[0].field.as_deref()),
        (2, Some("cop")),
        "{p:?}"
    );
    let header = Demand::parse("time,demand\n").unwrap_err();
    assert_eq!(header[0].line, 1);
}
