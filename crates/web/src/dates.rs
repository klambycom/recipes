//! Calendar dates in forms: today in `Europe/Stockholm`, and a past date
//! typed as `YYYY-MM-DD`. Each form maps [`PastDateError`] to its own
//! messages.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// Today in `Europe/Stockholm` (ADR 0004), never in the system zone.
pub(crate) fn today() -> Date {
    let zone =
        TimeZone::get("Europe/Stockholm").expect("the bundled time-zone data has Europe/Stockholm");
    Timestamp::now().to_zoned_datetime(zone).date()
}

/// Why a date that can't be in the future was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PastDateError {
    Empty,
    /// Not a date written `YYYY-MM-DD`.
    Malformed,
    /// After today.
    Future,
}

/// Parses a date field: a date written `YYYY-MM-DD`, after trimming, and
/// not after `today`.
pub(crate) fn parse_past_date(input: &str, today: Date) -> Result<Date, PastDateError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(PastDateError::Empty);
    }
    // jiff also reads forms such as `20261224` or a date with a time, so the
    // shape is checked first.
    let shaped = input.len() == 10
        && input.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return Err(PastDateError::Malformed);
    }
    let date: Date = input.parse().map_err(|_| PastDateError::Malformed)?;
    if date > today {
        return Err(PastDateError::Future);
    }
    Ok(date)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    const TODAY: Date = date(2026, 12, 23);

    #[test]
    fn past_date_accepts_today_and_past_dates() {
        for (input, expected) in [
            ("2026-12-23", TODAY),
            (" 2026-12-23 ", TODAY),
            ("2026-12-22", date(2026, 12, 22)),
            ("2024-02-29", date(2024, 2, 29)),
        ] {
            assert_eq!(parse_past_date(input, TODAY), Ok(expected), "{input:?}");
        }
    }

    #[test]
    fn past_date_refuses_future_dates() {
        for input in ["2026-12-24", "2027-01-01"] {
            assert_eq!(
                parse_past_date(input, TODAY),
                Err(PastDateError::Future),
                "{input:?}"
            );
        }
    }

    #[test]
    fn past_date_refuses_an_empty_value() {
        for input in ["", "  "] {
            assert_eq!(
                parse_past_date(input, TODAY),
                Err(PastDateError::Empty),
                "{input:?}"
            );
        }
    }

    #[test]
    fn past_date_refuses_anything_but_yyyy_mm_dd() {
        for input in [
            "23/12/2026",
            "20261223",
            "2026-12-23T12:00",
            "2026-1-5",
            "2026-02-30",
            "2026-13-01",
            "+2026-12-2",
            "yesterday",
        ] {
            assert_eq!(
                parse_past_date(input, TODAY),
                Err(PastDateError::Malformed),
                "{input:?}"
            );
        }
    }

    #[test]
    fn today_is_a_date_in_stockholm() {
        let zone = TimeZone::get("Europe/Stockholm").unwrap();
        let before = Timestamp::now().to_zoned_datetime(zone.clone()).date();
        let today = today();
        let after = Timestamp::now().to_zoned_datetime(zone).date();
        assert!(before <= today && today <= after, "{today}");
    }
}
