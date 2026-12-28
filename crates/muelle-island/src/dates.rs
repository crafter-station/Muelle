//! Local days and times: Gregorian day sums (pure), and the names of the
//! user's own Windows region.

use crate::i18n::{tr, trf};
use crate::shell::clock;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount64};
use windows::core::{HSTRING, PCWSTR};

/// Minutes of local time since 1 January 1970, as the clock on the wall shows.
pub const DAY_MIN: i64 = 24 * 60;

/// How long the bin stays armed for a second click.
const CLEAR_CONFIRM_MS: u64 = 3000;

/// Milliseconds since the start of 1970 (UTC).
pub fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The tick count: for waiting a moment, not for dates.
pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Short "how long ago" for a card footer.
pub fn relative_time(now: i64, at: i64) -> String {
    let s = (now - at).max(0) / 1000;
    match s {
        0..60 => tr("now").into(),
        60..3600 => trf("{}m", &[&(s / 60)]),
        3600..86_400 => trf("{}h", &[&(s / 3600)]),
        _ => trf("{}d", &[&(s / 86_400)]),
    }
}

/// The bin clears only on a second click made soon after the first.
pub fn clear_confirmed(armed_at: Option<u64>, now: u64) -> bool {
    armed_at.is_some_and(|t| now.saturating_sub(t) <= CLEAR_CONFIRM_MS)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    /// 1..=12
    pub month: u8,
    pub day: u8,
}

impl Day {
    pub fn today() -> Day {
        let t = unsafe { GetLocalTime() };
        Day {
            year: t.wYear.into(),
            month: t.wMonth as u8,
            day: t.wDay as u8,
        }
    }

    /// Days since 1 January 1970.
    pub fn number(self) -> i64 {
        // Years counted from March put the leap day last.
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = (i64::from(self.month) + 9) % 12;
        let doy = (153 * m + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    pub fn from_number(n: i64) -> Day {
        let z = n + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Day {
            year: (yoe + era * 400 + i64::from(month <= 2)) as i32,
            month: month as u8,
            day: (doy - (153 * mp + 2) / 5 + 1) as u8,
        }
    }

    /// 0 = Monday .. 6 = Sunday.
    pub fn weekday(self) -> u8 {
        (self.number() + 3).rem_euclid(7) as u8
    }

    /// In the user's language, by a Windows date picture (`dddd`, `MMMM yyyy`).
    pub fn text(self, picture: &str) -> String {
        let t = SYSTEMTIME {
            wYear: self.year as u16,
            wMonth: self.month.into(),
            wDay: self.day.into(),
            ..Default::default()
        };
        let mut buf = [0u16; 96];
        let n = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(&t),
                &HSTRING::from(picture),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        String::from_utf16_lossy(
            &buf[..usize::try_from(n)
                .unwrap_or(0)
                .saturating_sub(1)
                .min(buf.len())],
        )
    }
}

/// Now, in minutes of local time since 1970.
pub fn now() -> i64 {
    let t = unsafe { GetLocalTime() };
    Day::today().number() * DAY_MIN + i64::from(t.wHour) * 60 + i64::from(t.wMinute)
}

/// How far `d` is from `today`, in words.
pub fn distance(d: Day, today: Day) -> String {
    match d.number() - today.number() {
        0 => tr("Today").into(),
        1 => tr("Tomorrow").into(),
        -1 => tr("Yesterday").into(),
        n if n > 0 => trf("In {} days", &[&n]),
        n => trf("{} days ago", &[&-n]),
    }
}

/// "Today, 18:00", "Friday 11 Dec, 18:00".
pub fn when_text(at: i64, now: i64) -> String {
    let (d, today) = (
        Day::from_number(at.div_euclid(DAY_MIN)),
        Day::from_number(now.div_euclid(DAY_MIN)),
    );
    let day = match d.number() - today.number() {
        -1..=1 => distance(d, today),
        _ => d.text("dddd d MMM"),
    };
    format!("{day}, {}", clock::time_of(at.rem_euclid(DAY_MIN) as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Day {
        Day { year, month, day }
    }

    #[test]
    fn days_count_there_and_back_over_centuries() {
        assert_eq!(d(1970, 1, 1).number(), 0);
        assert_eq!(d(2026, 12, 7).number(), 20_794);
        let (from, to) = (d(1799, 12, 25).number(), d(2101, 1, 5).number());
        let mut before = Day::from_number(from - 1);
        for n in from..to {
            let day = Day::from_number(n);
            assert_eq!(day.number(), n);
            assert!(day > before, "{before:?} then {day:?}");
            before = day;
        }
    }

    #[test]
    fn weekdays_match_known_dates() {
        assert_eq!(d(2026, 12, 7).weekday(), 0); // a Monday
        assert_eq!(d(2000, 2, 29).weekday(), 1); // a Tuesday
    }

    #[test]
    fn distances_read_naturally() {
        let t = d(2026, 12, 7);
        assert_eq!(distance(t, t), "Today");
        assert_eq!(distance(d(2026, 12, 8), t), "Tomorrow");
        assert_eq!(distance(d(2026, 12, 6), t), "Yesterday");
        assert_eq!(distance(d(2026, 12, 25), t), "In 18 days");
        assert_eq!(distance(d(2026, 11, 7), t), "30 days ago");
    }
}
