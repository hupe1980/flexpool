//! The alarm engine, the journal, the handover and the KPIs.
#![expect(clippy::unwrap_used, reason = "tests")]

use flexpool_alarms::{
    Action, AlarmState, Condition, Definitions, Engine, Kind, MAX_RECORDS, Refusal, alarm_id,
    handover, kpis, verify,
};
use flexpool_rules::RuleBook;
use time::macros::date;

const T: i64 = 1_759_356_000; // 2025-10-02 00:00 Berlin

fn defs() -> Definitions {
    Definitions::from_book(&RuleBook::bundled().unwrap(), date!(2025 - 10 - 02)).unwrap()
}

fn cond(rule: &str, subject: &str, since: i64) -> Condition {
    Condition {
        rule: rule.into(),
        subject: subject.into(),
        since,
        affected: 1,
    }
}

const OFFLINE: &str = "alarm.asset-offline";
const CONN: &str = "alarm.connection-down";

/// US1/AC1–2: raised only after the on-delay, dated begin + delay; a blip raises nothing.
#[test]
fn alarms_wait_for_their_delay_and_are_dated_by_it() {
    let d = defs();
    let mut e = Engine::default();
    let blip = [cond(OFFLINE, "a", T)];
    assert!(
        e.evaluate(&d, T + 299, &blip).is_empty(),
        "5 min on-delay not yet over"
    );
    assert!(
        e.evaluate(&d, T + 400, &[]).is_empty(),
        "gone before its delay: nothing raised"
    );
    assert!(e.alarms().next().is_none());

    // A sandbox clock that jumps two hours past the begin dates the alarm at begin + delay.
    let r = e.evaluate(&d, T + 7200, &[cond(OFFLINE, "a", T + 500)]);
    assert_eq!(r.len(), 1);
    assert_eq!(
        (r[0].kind(), r[0].body.at, r[0].body.priority),
        (Some(Kind::Raised), T + 800, Some(3))
    );
    let a = e.alarm(&alarm_id(OFFLINE, "a")).unwrap();
    assert_eq!(
        (a.state, a.raised_at),
        (AlarmState::ActiveUnacknowledged, T + 800)
    );
}

/// US1/AC4–5: acknowledged alarms leave when they clear; cleared unacknowledged ones wait as
/// "returned" until acknowledged; clearing waits for the off-delay.
#[test]
fn acknowledgement_and_return_follow_isa_18_2() {
    let d = defs();
    let mut e = Engine::default();
    let id = alarm_id(OFFLINE, "a");
    e.evaluate(&d, T + 300, &[cond(OFFLINE, "a", T)]);
    e.act(&d, "alice", T + 310, Action::Acknowledge(id.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(
        e.act(&d, "alice", T + 320, Action::Acknowledge(id.clone()))
            .unwrap(),
        None,
        "idempotent"
    );
    let a = e.alarm(&id).unwrap();
    assert_eq!(
        (a.state, a.acknowledged_by.as_deref()),
        (AlarmState::ActiveAcknowledged, Some("alice"))
    );
    assert!(
        e.evaluate(&d, T + 400, &[]).is_empty(),
        "off-delay of 60 s starts"
    );
    assert_eq!(e.evaluate(&d, T + 460, &[]).len(), 1);
    assert!(e.alarm(&id).is_none(), "acknowledged and cleared: gone");

    let b = alarm_id(OFFLINE, "b");
    e.evaluate(&d, T + 1000, &[cond(OFFLINE, "b", T + 600)]);
    e.evaluate(&d, T + 1000, &[]);
    e.evaluate(&d, T + 1100, &[]);
    assert_eq!(
        e.alarm(&b).unwrap().state,
        AlarmState::ReturnedUnacknowledged
    );
    e.act(&d, "bob", T + 1200, Action::Acknowledge(b.clone()))
        .unwrap();
    assert!(e.alarm(&b).is_none());
    assert_eq!(
        e.act(&d, "bob", T + 1200, Action::Acknowledge(b)),
        Err(Refusal::NotFound(alarm_id(OFFLINE, "b")))
    );
}

/// alarms/SR-004: shelving needs a reason, is bounded, and returns by itself.
#[test]
fn sr_004_shelving_is_bounded_and_returns() {
    let d = defs();
    let mut e = Engine::default();
    let id = alarm_id("alarm.pool-availability", "sued");
    e.evaluate(&d, T + 120, &[cond("alarm.pool-availability", "sued", T)]);
    let shelve = |minutes, reason: &str| Action::Shelve {
        alarm: id.clone(),
        minutes,
        reason: reason.into(),
    };
    assert!(matches!(
        e.act(&d, "a", T + 130, shelve(60, " ")),
        Err(Refusal::Text(_))
    ));
    assert_eq!(
        e.act(&d, "a", T + 130, shelve(9 * 60, "maintenance")),
        Err(Refusal::TooLong(480))
    );
    assert!(matches!(
        e.act(&d, "a", T + 130, shelve(60, "bad\u{1b}[31m")),
        Err(Refusal::Text(_))
    ));
    let r = e
        .act(&d, "a", T + 130, shelve(60, "PV park under maintenance"))
        .unwrap()
        .unwrap();
    assert_eq!(
        (r.body.until, r.body.who.as_deref()),
        (Some(T + 130 + 3600), Some("a"))
    );
    assert!(e.alarm(&id).unwrap().shelved.is_some());
    // Still present an hour later: it comes back by itself, and the return is journaled.
    let back = e.evaluate(
        &d,
        T + 130 + 3600,
        &[cond("alarm.pool-availability", "sued", T)],
    );
    assert_eq!(
        back.iter().map(|r| r.kind()).collect::<Vec<_>>(),
        vec![Some(Kind::Returned)]
    );
    assert!(e.alarm(&id).unwrap().shelved.is_none());
}

/// alarms/SR-007: one alarm per rule and subject however often the condition flaps.
#[test]
fn sr_007_one_alarm_per_cause_however_it_flaps() {
    let d = defs();
    let mut e = Engine::default();
    let mut now = T;
    for i in 0..50 {
        let mut c = cond(CONN, "cloud", now - 30);
        c.affected = 1000;
        e.evaluate(&d, now, &[c]);
        now += if i % 2 == 0 { 10 } else { 70 };
        e.evaluate(&d, now, &[]);
        now += 70;
    }
    assert!(e.alarms().count() <= 1);
    let active: Vec<_> = e.alarms().collect();
    assert!(active.iter().all(|a| a.affected == 1000));
    assert!(e.journal().len() <= MAX_RECORDS);
}

/// SC-003 basis: replaying the journal gives exactly the state that was built live.
#[test]
fn replay_equals_live() {
    let d = defs();
    let mut e = Engine::default();
    e.evaluate(
        &d,
        T + 400,
        &[
            cond(OFFLINE, "a", T),
            cond(CONN, "c", T + 300),
            cond(OFFLINE, "x", T),
        ],
    );
    e.act(
        &d,
        "alice",
        T + 410,
        Action::Acknowledge(alarm_id(OFFLINE, "a")),
    )
    .unwrap();
    e.act(
        &d,
        "alice",
        T + 420,
        Action::Shelve {
            alarm: alarm_id(CONN, "c"),
            minutes: 30,
            reason: "known".into(),
        },
    )
    .unwrap();
    e.act(
        &d,
        "alice",
        T + 430,
        Action::Note("Gateway Süd tauscht der Betreiber morgen.".into()),
    )
    .unwrap();
    e.evaluate(
        &d,
        T + 500,
        &[cond(OFFLINE, "a", T), cond(CONN, "c", T + 300)],
    );
    e.evaluate(
        &d,
        T + 600,
        &[cond(OFFLINE, "a", T), cond(CONN, "c", T + 300)],
    );
    let text: String = e.journal().records().map(|r| r.to_line() + "\n").collect();
    let again = Engine::replay(verify(&text).unwrap());
    assert_eq!(
        again.alarms().collect::<Vec<_>>(),
        e.alarms().collect::<Vec<_>>()
    );
    assert_eq!(again.journal().len(), e.journal().len());
}

/// alarms/SR-002: any altered, removed, inserted or reordered line is found and named.
#[test]
fn sr_002_tampering_is_detected_with_its_line() {
    let d = defs();
    let mut e = Engine::default();
    for i in 0..25 {
        e.evaluate(
            &d,
            T + i * 1000 + 300,
            &[cond(OFFLINE, &format!("a{i}"), T + i * 1000)],
        );
        e.act(
            &d,
            "alice",
            T + i * 1000 + 310,
            Action::Acknowledge(alarm_id(OFFLINE, &format!("a{i}"))),
        )
        .unwrap();
    }
    let lines: Vec<String> = e.journal().records().map(|r| r.to_line()).collect();
    assert!(
        lines.len() >= 50,
        "raised, acknowledged and cleared records"
    );
    let join = |ls: &[String]| ls.iter().map(|l| format!("{l}\n")).collect::<String>();
    assert_eq!(verify(&join(&lines)).unwrap().len(), lines.len());

    let mut altered = lines.clone();
    altered[19] = altered[19].replacen("\"at\":1759", "\"at\":1758", 1); // backdate one record
    assert_ne!(altered[19], lines[19]);
    assert_eq!(verify(&join(&altered)).unwrap_err().line, 20);

    let mut removed = lines.clone();
    removed.remove(19);
    assert_eq!(verify(&join(&removed)).unwrap_err().line, 20);

    let mut swapped = lines.clone();
    swapped.swap(19, 20);
    assert_eq!(verify(&join(&swapped)).unwrap_err().line, 20);

    let mut inserted = lines;
    inserted.insert(10, inserted[9].clone());
    assert_eq!(verify(&join(&inserted)).unwrap_err().line, 11);
}

/// alarms/SR-008: notes are bounded plain text; markup stays text and the journal stays one line.
#[test]
fn sr_008_notes_are_plain_text_within_limits() {
    let d = defs();
    let mut e = Engine::default();
    let note = |t: &str| Action::Note(t.into());
    let r = e
        .act(&d, "a", T, note("<script>alert(1)</script>\nzweite Zeile"))
        .unwrap()
        .unwrap();
    assert!(!r.to_line().contains('\n'), "one JSON line");
    assert_eq!(
        r.body.text.as_deref(),
        Some("<script>alert(1)</script>\nzweite Zeile")
    );
    for bad in ["", "   ", "nul\u{0}", "esc\u{1b}"] {
        assert!(
            matches!(e.act(&d, "a", T, note(bad)), Err(Refusal::Text(_))),
            "{bad:?}"
        );
    }
    assert!(matches!(
        e.act(&d, "a", T, note(&"x".repeat(2001))),
        Err(Refusal::Text(_))
    ));
    assert!(e.act(&d, "a", T, note(&"x".repeat(2000))).is_ok());
}

/// US3/AC1, AC3: the handover lists the shift from the records.
#[test]
fn the_handover_is_generated_from_the_records() {
    let d = defs();
    let mut e = Engine::default();
    e.evaluate(
        &d,
        T + 400,
        &[
            cond(OFFLINE, "a", T),
            cond("alarm.pool-availability", "p", T),
        ],
    );
    e.act(
        &d,
        "night",
        T + 500,
        Action::Shelve {
            alarm: alarm_id(OFFLINE, "a"),
            minutes: 60,
            reason: "Wartung".into(),
        },
    )
    .unwrap();
    e.act(
        &d,
        "night",
        T + 600,
        Action::Note("Pool p: Netzbetreiber informiert.".into()),
    )
    .unwrap();
    e.act(&d, "morning", T + 700, Action::AcceptHandover)
        .unwrap();
    let h = handover(&e, T, T + 8 * 3600);
    assert_eq!(h.active.len(), 1);
    assert_eq!(h.active[0].priority, 1);
    assert_eq!(h.shelved.len(), 1);
    assert_eq!(h.raised_by_priority, [1, 0, 1]);
    assert_eq!(h.notes.len(), 1);
    assert_eq!(h.accepted.unwrap().body.who.as_deref(), Some("morning"));
}

/// US5/AC1–2: a burst of 12 in 10 minutes is a flood; an alarm older than 24 h is standing.
#[test]
fn kpis_report_floods_standing_and_chattering() {
    let d = defs();
    let mut standing = Engine::default();
    let old = [cond(OFFLINE, "old", T - 2 * 86_400)];
    standing.evaluate(&d, T, &old);
    standing.evaluate(&d, T + 3600, &old);
    assert_eq!(
        kpis(&standing, &d, T + 3600).standing,
        1,
        "active for two days"
    );

    let mut e = Engine::default();
    let now = T + 3600;
    for i in 0..12 {
        e.evaluate(
            &d,
            now + i * 40,
            &[cond(OFFLINE, &format!("burst{i}"), now + i * 40 - 300)],
        );
    }
    for i in 0..3 {
        e.evaluate(
            &d,
            now + 1000 + i * 15,
            &[cond(CONN, "flappy", now + 1000 + i * 15 - 30)],
        );
        e.evaluate(&d, now + 1000 + i * 15 + 1, &[]);
        e.evaluate(&d, now + 1000 + i * 15 + 62, &[]);
    }
    let k = kpis(&e, &d, now + 2000);
    assert!(k.peak_10min >= 12 && k.flood, "{k:?}");
    assert_eq!(k.standing, 0);
    assert!((k.target_per_10min - 1.0).abs() < f64::EPSILON);
    assert!(
        k.top
            .iter()
            .any(|t| t.alarm == alarm_id(CONN, "flappy") && t.count == 3),
        "{k:?}"
    );
}

/// Review H1: a record that cannot be written changes nothing — memory never runs ahead of the file.
#[test]
fn a_failed_journal_write_changes_nothing() {
    let d = defs();
    let mut e = Engine::default();
    e.evaluate(&d, T + 300, &[cond(OFFLINE, "a", T)]);
    let before = (e.journal().len(), e.alarm(&alarm_id(OFFLINE, "a")).cloned());
    let r = e.act_into(
        &d,
        "alice",
        T + 310,
        Action::Acknowledge(alarm_id(OFFLINE, "a")),
        &mut |_| Err("no space left on device".into()),
    );
    assert!(matches!(r, Err(Refusal::Storage(_))), "{r:?}");
    assert_eq!(
        (e.journal().len(), e.alarm(&alarm_id(OFFLINE, "a")).cloned()),
        before
    );
    let raised = e.evaluate_into(&d, T + 400, &[cond(OFFLINE, "b", T)], &mut |_| {
        Err("disk".into())
    });
    assert!(raised.is_err());
    assert!(
        e.alarm(&alarm_id(OFFLINE, "b")).is_none(),
        "an unwritten raise is not an alarm"
    );
}

/// Review H2: a shelving outlives its alarm clearing — a chattering alarm stays on the shelf.
#[test]
fn a_shelving_survives_the_alarm_clearing_and_returning() {
    let d = defs();
    let mut e = Engine::default();
    let id = alarm_id(CONN, "flappy");
    e.evaluate(&d, T + 30, &[cond(CONN, "flappy", T)]);
    e.act(
        &d,
        "op",
        T + 40,
        Action::Shelve {
            alarm: id.clone(),
            minutes: 240,
            reason: "chattering link".into(),
        },
    )
    .unwrap();
    e.evaluate(&d, T + 100, &[]);
    e.evaluate(&d, T + 200, &[]);
    assert!(e.alarm(&id).is_none(), "cleared");
    e.evaluate(&d, T + 3600, &[cond(CONN, "flappy", T + 3500)]);
    let back = e.alarm(&id).unwrap();
    assert!(
        back.shelved.is_some(),
        "re-raised onto the shelf, not into the operator's face"
    );
    let returned = e.evaluate(&d, T + 40 + 240 * 60, &[cond(CONN, "flappy", T + 3500)]);
    assert!(returned.iter().any(|r| r.kind() == Some(Kind::Returned)));
    assert!(e.alarm(&id).unwrap().shelved.is_none());
    let replayed = Engine::replay(e.journal().records().cloned().collect());
    assert_eq!(
        replayed.alarms().collect::<Vec<_>>(),
        e.alarms().collect::<Vec<_>>()
    );
}

/// Review M1: a raise is never dated before the alarm's last clear or before the engine watched.
#[test]
fn raises_are_never_dated_before_the_last_clear_or_the_start() {
    let d = defs();
    let mut e = Engine::default();
    let id = alarm_id(OFFLINE, "a");
    e.evaluate(&d, T + 300, &[cond(OFFLINE, "a", T)]);
    e.act(&d, "op", T + 310, Action::Acknowledge(id.clone()))
        .unwrap();
    e.evaluate(&d, T + 400, &[]);
    e.evaluate(&d, T + 460, &[]);
    assert!(e.alarm(&id).is_none());
    let r = e.evaluate(&d, T + 900, &[cond(OFFLINE, "a", T)]); // the same old "since" comes back
    assert_eq!(r[0].body.at, T + 460, "not before the clear at T+460");

    let mut fresh = Engine::default();
    fresh.observe_from(T + 10 * 86_400);
    let r = fresh.evaluate(&d, T + 10 * 86_400 + 5, &[cond(OFFLINE, "x", T)]);
    assert_eq!(
        r[0].body.at,
        T + 10 * 86_400,
        "dated when the engine started watching, not days ago"
    );
}

/// book/SR-003: halts and resumes are journal records with who and reason; the halt state is folded
/// from the journal (and survives a replay); reasons are checked; the handover lists trading events.
#[test]
fn book_sr_003_trading_events_are_journaled_and_replayed() {
    let d = defs();
    let mut e = Engine::default();
    let trade = |kind, text: &str| Action::Trading {
        kind,
        text: text.to_owned(),
    };
    assert!(e.halt().is_none());
    assert!(
        matches!(
            e.act(&d, "alice", 100, trade(Kind::Halted, "")),
            Err(Refusal::Text(_))
        ),
        "a reason is required"
    );
    assert!(matches!(
        e.act(&d, "alice", 100, trade(Kind::Halted, "bad\u{7}bell")),
        Err(Refusal::Text(_))
    ));
    assert!(matches!(
        e.act(&d, "alice", 100, trade(Kind::Note, "x")),
        Err(Refusal::Text(_))
    ));
    let r = e
        .act(
            &d,
            "alice",
            100,
            trade(Kind::Released, "2025-10-02 blend balanced sha256:ab"),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (r.kind(), r.body.who.as_deref()),
        (Some(Kind::Released), Some("alice"))
    );
    e.act(&d, "bob", 200, trade(Kind::Halted, "venue outage"))
        .unwrap()
        .unwrap();
    assert!(
        e.act(&d, "bob", 210, trade(Kind::Halted, "again"))
            .unwrap()
            .is_none(),
        "halting twice changes nothing"
    );
    let h = e.halt().unwrap();
    assert_eq!(
        (h.since, h.by.as_str(), h.reason.as_str()),
        (200, "bob", "venue outage")
    );
    let replayed = Engine::replay(e.journal().records().cloned().collect());
    assert_eq!(replayed.halt(), e.halt(), "the halt survives a restart");
    e.act(&d, "carol", 300, trade(Kind::Resumed, "venue back"))
        .unwrap()
        .unwrap();
    assert!(e.halt().is_none());
    assert!(
        e.act(&d, "carol", 310, trade(Kind::Resumed, "twice"))
            .unwrap()
            .is_none()
    );
    let text: String = e
        .journal()
        .records()
        .map(|r| serde_json::to_string(r).unwrap() + "\n")
        .collect();
    assert_eq!(
        verify(&text).unwrap().len(),
        3,
        "the chain verifies; repeated halts and resumes add nothing"
    );
    let ho = handover(&e, 0, 400);
    assert_eq!(
        ho.trading
            .iter()
            .map(|r| r.kind().unwrap())
            .collect::<Vec<_>>(),
        vec![Kind::Released, Kind::Halted, Kind::Resumed]
    );
}

/// 027-durable-outbox/SR-001: an obligation is state, not a record in the window — it survives
/// more than `MAX_RECORDS` later records, and a refused outbox record writes nothing.
#[test]
fn an_obligation_outlives_the_in_memory_window() {
    use flexpool_alarms::{Body, DeliveryError, Engine, Journal, Kind, MAX_RECORDS};
    let mut j = Journal::default();
    let mut records = vec![j.append(Body {
        at: 1,
        kind: Some(Kind::Owed),
        event: Some("offer-1".into()),
        digest: Some("sha256:ab".into()),
        receivers: Some(vec!["0123456789abcdef".into()]),
        text: Some("de.flexpool.flex.offer.sent".into()),
        ..Body::default()
    })];
    for i in 0..=MAX_RECORDS {
        records.push(j.append(Body {
            at: 2 + i64::try_from(i).unwrap_or_default(),
            kind: Some(Kind::Note),
            text: Some("n".into()),
            ..Body::default()
        }));
    }
    let mut e = Engine::replay(records);
    assert!(
        e.journal().records().all(|r| r.seq > 1),
        "the owed record left the window"
    );
    let open: Vec<_> = e.obligations().open().map(|o| o.event.clone()).collect();
    assert_eq!(open, ["offer-1"]);
    let mut written = 0;
    let other = e.record_delivery(
        Body {
            at: 99_999_999,
            kind: Some(Kind::Owed),
            event: Some("offer-1".into()),
            digest: Some("sha256:cd".into()),
            receivers: Some(vec!["0123456789abcdef".into()]),
            ..Body::default()
        },
        &mut |_| {
            written += 1;
            Ok(())
        },
    );
    assert!(matches!(other, Err(DeliveryError::Conflict(_))));
    assert_eq!(written, 0);
    let delivered = e.record_delivery(
        Body {
            at: 99_999_999,
            kind: Some(Kind::Delivered),
            event: Some("offer-1".into()),
            receiver: Some("0123456789abcdef".into()),
            status: Some(204),
            ..Body::default()
        },
        &mut |_| Ok(()),
    );
    assert!(delivered.is_ok());
    assert_eq!(e.obligations().open().count(), 0);
}
