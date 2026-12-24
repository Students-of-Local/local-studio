use std::time::{SystemTime, UNIX_EPOCH};

use eukhe_types::calendar::civil_from_days;

pub(crate) const DAY_MS: i64 = 86_400_000;

#[must_use]
pub fn now_ms() -> i64 {
    epoch_ms(SystemTime::now())
}

pub(crate) fn epoch_ms(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn days_since_epoch(ms: i64) -> i64 {
    ms.div_euclid(DAY_MS)
}

pub(crate) fn day_key(ms: i64) -> String {
    let (year, month, day) = civil_from_days(days_since_epoch(ms));
    format!("{year:04}-{month:02}-{day:02}")
}

pub(crate) fn monday_of(ms: i64) -> i64 {
    let days = days_since_epoch(ms);
    let weekday_from_monday = (days + 3).rem_euclid(7);
    (days - weekday_from_monday) * DAY_MS
}
