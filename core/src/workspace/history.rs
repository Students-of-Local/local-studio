use super::model::TokenHistory;
use super::time::{day_key, days_since_epoch, DAY_MS};

pub(crate) const HEATMAP_DAYS: usize = 378;
const YEAR_DAYS: i64 = 365;

pub(crate) struct DayTokens {
    pub(crate) day: i64,
    pub(crate) read: u64,
    pub(crate) written: u64,
}

pub(crate) fn heatmap_slot<T>(daily: &mut [T], day: i64, today: i64) -> Option<&mut T> {
    daily.iter_mut().nth_back(usize::try_from(today - day).ok()?)
}

pub(crate) fn token_history(
    days: impl IntoIterator<Item = DayTokens>,
    first_day: Option<i64>,
    now: i64,
) -> TokenHistory {
    let today = days_since_epoch(now);
    let mut daily = vec![0_u64; HEATMAP_DAYS];
    let mut history = TokenHistory { last_day: day_key(now), ..TokenHistory::default() };
    let mut since = first_day;
    let mut busiest_day: Option<i64> = None;
    for DayTokens { day, read, written } in days {
        since = Some(since.map_or(day, |since| since.min(day)));
        let tokens = read.saturating_add(written);
        history.read = history.read.saturating_add(read);
        history.written = history.written.saturating_add(written);
        let age = today - day;
        if (0..7).contains(&age) {
            history.last_week = history.last_week.saturating_add(tokens);
        }
        if tokens > 0 && (0..YEAR_DAYS).contains(&age) {
            history.active_days += 1;
            if tokens > history.busiest_tokens {
                history.busiest_tokens = tokens;
                busiest_day = Some(day);
            }
        }
        if let Some(slot) = heatmap_slot(&mut daily, day, today) {
            *slot = slot.saturating_add(tokens);
        }
    }
    history.total = history.read.saturating_add(history.written);
    history.since_day = since.map(|since| day_key(since * DAY_MS));
    history.tracked_days = since.map_or(0, |since| u32::try_from((today - since + 1).clamp(0, YEAR_DAYS)).unwrap_or(0));
    history.busiest_day = busiest_day.map(|day| day_key(day * DAY_MS));
    history.daily = daily;
    history
}
