//! ISP arithmetic on ordinary and DST change days `[UFTP §4.2.1]`.

use uftp::jiff::Timestamp;
use uftp::*;

fn grid(day: &str, zone: &str) -> DayGrid {
    DayGrid::new(
        day.parse().unwrap(),
        zone.parse().unwrap(),
        IspDuration::PT15M,
    )
    .unwrap()
}

#[test]
fn ordinary_day_has_96() {
    let g = grid("2026-12-01", "Europe/Amsterdam");
    assert_eq!(g.count(), 96);
    let (start, end) = g.interval(1).unwrap();
    assert_eq!(start, "2026-11-30T23:00:00Z".parse::<Timestamp>().unwrap());
    assert_eq!(end, "2026-11-30T23:15:00Z".parse::<Timestamp>().unwrap());
}

#[test]
fn spring_change_day_has_92() {
    assert_eq!(grid("2026-03-29", "Europe/Amsterdam").count(), 92);
    assert_eq!(grid("2026-03-29", "Europe/Berlin").count(), 92);
}

#[test]
fn autumn_change_day_has_100_and_isp_9_starts_at_0100_utc() {
    let g = grid("2026-10-25", "Europe/Amsterdam");
    assert_eq!(g.count(), 100);
    // 00:00 local is 22:00 UTC the day before (CEST, +02:00); ISP 9 starts two hours later.
    assert_eq!(
        g.interval(9).unwrap().0,
        "2026-10-25T00:00:00Z".parse::<Timestamp>().unwrap()
    );
    // The repeated hour: ISPs 9–12 (02:00–03:00 CEST) and 13–16 (02:00–03:00 CET) are distinct instants.
    assert_eq!(
        g.interval(13).unwrap().0,
        "2026-10-25T01:00:00Z".parse::<Timestamp>().unwrap()
    );
    assert_eq!(g.isp_at("2026-10-25T01:07:00Z".parse().unwrap()), Some(13));
}

#[test]
fn intervals_and_isp_at_agree() {
    for day in ["2026-03-29", "2026-10-25", "2026-07-01"] {
        let g = grid(day, "Europe/Berlin");
        for n in 1..=g.count() {
            let (s, e) = g.interval(n).unwrap();
            assert_eq!(g.isp_at(s), Some(n));
            assert_eq!(e.as_second() - s.as_second(), 900);
        }
        assert_eq!(
            g.isp_at(g.interval(g.count()).unwrap().1),
            None,
            "the end of the day is outside it"
        );
        assert!(g.interval(0).is_err());
        assert!(g.interval(g.count() + 1).is_err());
    }
}

#[test]
fn crossing_the_period_is_refused() {
    let g = grid("2026-12-01", "Europe/Amsterdam");
    let e = g.check(&[IspSpan::new(95, 3).unwrap()]).unwrap_err();
    assert!(
        e.rule_ref().contains("may not cross period boundaries"),
        "{e}"
    );
    assert!(g.check(&[IspSpan::new(95, 2).unwrap()]).is_ok());
    // On the spring day the same span ends past ISP 92.
    assert!(
        grid("2026-03-29", "Europe/Amsterdam")
            .check(&[IspSpan::new(90, 4).unwrap()])
            .is_err()
    );
}

#[test]
fn double_addressing_is_refused() {
    let g = grid("2026-12-01", "Europe/Amsterdam");
    let e = g
        .check(&[IspSpan::new(1, 5).unwrap(), IspSpan::new(5, 1).unwrap()])
        .unwrap_err();
    assert!(e.message().contains("ISP 5 is addressed twice"), "{e}");
    assert!(
        g.check(&[IspSpan::new(1, 4).unwrap(), IspSpan::new(5, 1).unwrap()])
            .is_ok()
    );
}

#[test]
fn hourly_isps_on_a_change_day() {
    let g = DayGrid::new(
        "2026-10-25".parse().unwrap(),
        "Europe/Amsterdam".parse().unwrap(),
        IspDuration::from_minutes(60).unwrap(),
    )
    .unwrap();
    assert_eq!(g.count(), 25);
}

#[test]
fn half_hour_dst_shift_does_not_fit_hourly_isps() {
    // Australia/Lord_Howe shifts by 30 minutes: its change days are not whole hours.
    let e = DayGrid::new(
        "2026-04-05".parse().unwrap(),
        "Australia/Lord_Howe".parse().unwrap(),
        IspDuration::from_minutes(60).unwrap(),
    )
    .unwrap_err();
    assert!(e.message().contains("not a whole number"), "{e}");
}

// readable-refusals: each refusal names the value and what is allowed.
#[test]
fn span_refusals_name_value_and_range() {
    let zero = IspSpan::new(0, 4).unwrap_err().to_string();
    assert!(zero.contains("Start 0") && zero.contains("is 1"), "{zero}");
    let empty = IspSpan::new(5, 0).unwrap_err().to_string();
    assert!(
        empty.contains("ISP 5 with Duration 0") && empty.contains("at least 1"),
        "{empty}"
    );
    let huge = IspSpan::new(u32::MAX, 2).unwrap_err().to_string();
    assert!(
        huge.contains(&format!("ISP {} with Duration 2", u32::MAX)),
        "{huge}"
    );
    assert_eq!(IspSpan::single(7).unwrap(), IspSpan::new(7, 1).unwrap());
    assert!(IspSpan::single(0).is_err());
}
