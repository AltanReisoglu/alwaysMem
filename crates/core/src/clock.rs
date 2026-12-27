//! Where the time comes from. Tests bring their own, so that a month passes in seconds.

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// Gives milliseconds since 1970.
pub type Clock = Box<dyn Fn() -> u64 + Send>;

pub fn system() -> Clock {
    Box::new(|| Timestamp::now().as_millisecond().max(0) as u64)
}

pub(crate) fn timestamp(milliseconds: u64) -> Timestamp {
    i64::try_from(milliseconds)
        .ok()
        .and_then(|time| Timestamp::from_millisecond(time).ok())
        .unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The day and minute where this computer is, such as `2026-12-27 09:00`.
pub fn local(milliseconds: u64) -> String {
    timestamp(milliseconds)
        .to_zoned_datetime(TimeZone::system())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

/// The day where this computer is.
pub fn day(milliseconds: u64) -> String {
    local(milliseconds)[..10].to_owned()
}

/// When the day began where this computer is.
pub(crate) fn midnight(milliseconds: u64) -> u64 {
    let now = timestamp(milliseconds).to_zoned_datetime(TimeZone::system());
    now.start_of_day()
        .map_or(0, |start| start.timestamp().as_millisecond().max(0) as u64)
}
