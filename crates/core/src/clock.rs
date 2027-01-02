//! Where the time comes from. Tests bring their own, so that a month passes in seconds.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use crate::error::{Error, Result};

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

/// Until when something holds, such as `2027-01-05` for all of that day, or `2027-01-05 18:00`.
pub fn end(text: &str) -> Result<u64> {
    let text = text.trim();
    let end = match text.parse::<Date>() {
        // A time names its day too.
        Ok(date) if text.len() == "2027-01-05".len() => date
            .to_zoned_datetime(TimeZone::system())
            .and_then(|day| day.end_of_day())
            .map(|end| end.timestamp()),
        _ => return Ok(read_time(text)?.as_millisecond().max(0) as u64),
    };
    let end = end.map_err(|_| Error::Invalid(format!("{text:?} is no day")))?;
    Ok(end.as_millisecond().max(0) as u64)
}

/// The same the other way round: just the day if all of it counts.
pub fn until(end: u64) -> String {
    match midnight(end + 1) == end + 1 {
        true => day(end),
        false => local(end),
    }
}

pub(crate) fn read_time(text: &str) -> Result<Timestamp> {
    let text = text.trim();
    if let Ok(time) = text.parse::<Timestamp>() {
        return Ok(time);
    }
    text.parse::<DateTime>()
        .and_then(|time| time.to_zoned_datetime(TimeZone::system()))
        .map(|time| time.timestamp())
        .map_err(|_| {
            Error::Invalid(format!(
                "{text:?} is no time. Write it like 2026-12-28 09:00 or 2026-12-28T06:00:00Z"
            ))
        })
}

/// When the day began where this computer is.
pub(crate) fn midnight(milliseconds: u64) -> u64 {
    let now = timestamp(milliseconds).to_zoned_datetime(TimeZone::system());
    now.start_of_day()
        .map_or(0, |start| start.timestamp().as_millisecond().max(0) as u64)
}
