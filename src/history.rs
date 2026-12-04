//! Turns UPower's change log into the popup's 24 hourly bars and the
//! "Used (24h)" figure. UPower writes a sample only when the level or state
//! changes, so a level holds until the next sample. An hour before the first
//! sample has no data and stays empty: it is never filled with a guess.

/// One UPower history row: unix time, charge percent and device state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub time: u32,
    pub value: f64,
    pub state: u32,
}

/// UPower device states we act on.
const CHARGING: u32 = 1;
const DISCHARGING: u32 = 2;
/// State 0 is "unknown": UPower writes it when it starts up, with a 0% value
/// that is not a reading.
const UNKNOWN: u32 = 0;

pub const HOURS: usize = 24;
const HOUR: u32 = 3600;

/// One hour of history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HourBar {
    /// Charge level at the end of the hour, 0 to 100.
    pub level: f64,
    /// The level moved this hour (charging or draining), as opposed to
    /// sitting on AC at a limit or asleep.
    pub active: bool,
    /// The battery charged at some point this hour.
    pub charging: bool,
}

fn usable(samples: &[Sample]) -> Vec<Sample> {
    let mut list: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|s| s.state != UNKNOWN)
        .collect();
    list.sort_by_key(|s| s.time);
    list
}

/// The last sample at or before `time`, which is the level in force then.
fn held_at(samples: &[Sample], time: u32) -> Option<Sample> {
    samples.iter().rev().find(|s| s.time <= time).copied()
}

/// 24 bars, oldest first, for the 24 hours ending at `now`.
pub fn hourly(samples: &[Sample], now: u32) -> Vec<Option<HourBar>> {
    let samples = usable(samples);
    let start = now.saturating_sub(HOUR * HOURS as u32);

    (0..HOURS as u32)
        .map(|hour| {
            let from = start + hour * HOUR;
            let to = from + HOUR;
            let end = held_at(&samples, to)?;
            let opening = held_at(&samples, from);
            let inside: Vec<&Sample> = samples
                .iter()
                .filter(|s| s.time > from && s.time <= to)
                .collect();

            let states = opening
                .iter()
                .map(|s| s.state)
                .chain(inside.iter().map(|s| s.state));
            let charging = states.clone().any(|state| state == CHARGING);
            let active = states
                .into_iter()
                .any(|state| state == CHARGING || state == DISCHARGING);

            Some(HourBar {
                level: end.value,
                active,
                charging,
            })
        })
        .collect()
}

/// Percent of a full battery drained over the 24 hours ending at `now`: the
/// sum of every drop while discharging, so a day of drain and recharge can
/// pass 100%.
pub fn used_percent(samples: &[Sample], now: u32) -> f64 {
    let samples = usable(samples);
    let start = now.saturating_sub(HOUR * HOURS as u32);

    let mut window: Vec<Sample> = held_at(&samples, start).into_iter().collect();
    window.extend(samples.iter().filter(|s| s.time > start && s.time <= now));

    window
        .windows(2)
        .filter(|pair| pair[1].state == DISCHARGING || pair[0].state == DISCHARGING)
        .map(|pair| (pair[0].value - pair[1].value).max(0.0))
        // Fold from +0.0: `sum()` of no drops is -0.0, which prints as "-0%".
        .fold(0.0, |total, drop| total + drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u32 = 1_000_000;
    const DAY: u32 = HOUR * HOURS as u32;

    fn s(time: u32, value: f64, state: u32) -> Sample {
        Sample { time, value, state }
    }

    #[test]
    fn history_buckets_hold_the_level_across_hours() {
        // One reading two days ago, held all day at a charge limit.
        let bars = hourly(&[s(NOW - 2 * DAY, 79.0, 5)], NOW);
        assert_eq!(bars.len(), HOURS);
        assert!(bars
            .iter()
            .all(|bar| bar.is_some_and(|b| b.level == 79.0 && !b.active)));
    }

    #[test]
    fn history_gaps_stay_empty_before_the_first_sample() {
        let bars = hourly(&[s(NOW - 3 * HOUR + 60, 50.0, DISCHARGING)], NOW);
        assert!(bars[..21].iter().all(Option::is_none));
        assert!(bars[21..].iter().all(Option::is_some));
    }

    #[test]
    fn history_charging_hours_are_marked() {
        let samples = [
            s(NOW - DAY - 10, 40.0, DISCHARGING),
            s(NOW - 2 * HOUR + 60, 41.0, CHARGING),
            s(NOW - 2 * HOUR + 1800, 60.0, CHARGING),
            s(NOW - HOUR + 600, 80.0, 5),
        ];
        let bars = hourly(&samples, NOW);
        assert!(!bars[20].unwrap().charging);
        assert!(bars[22].unwrap().charging);
        assert_eq!(bars[22].unwrap().level, 60.0);
        // Charging carried into the last hour until the limit held it.
        assert!(bars[23].unwrap().charging);
        assert_eq!(bars[23].unwrap().level, 80.0);
    }

    #[test]
    fn history_skips_unknown_startup_rows() {
        let samples = [s(NOW - 2 * DAY, 79.0, 5), s(NOW - HOUR, 0.0, UNKNOWN)];
        let bars = hourly(&samples, NOW);
        assert_eq!(bars[23].unwrap().level, 79.0);
    }

    #[test]
    fn history_used_sums_drops_while_discharging() {
        let samples = [
            s(NOW - DAY - 100, 100.0, DISCHARGING),
            s(NOW - 20 * HOUR, 60.0, DISCHARGING),
            s(NOW - 19 * HOUR, 61.0, CHARGING),
            s(NOW - 10 * HOUR, 100.0, 4),
            s(NOW - 9 * HOUR, 90.0, DISCHARGING),
            s(NOW - HOUR, 31.0, DISCHARGING),
        ];
        // 100 -> 60 is 40, then 100 -> 90 is 10 and 90 -> 31 is 59.
        assert!((used_percent(&samples, NOW) - 109.0).abs() < 1e-9);
    }

    #[test]
    fn history_used_is_zero_on_ac() {
        let used = used_percent(&[s(NOW - 2 * DAY, 79.0, 5)], NOW);
        assert_eq!(used, 0.0);
        // Not -0.0, which would render as "-0%".
        assert_eq!(format!("{used:.0}%"), "0%");
    }
}
