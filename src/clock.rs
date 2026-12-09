//! Local time as the pet sees it: the calendar day of its morning greeting and the late
//! night, when it gets sleepy sooner. The platforms read the clock; this is arithmetic.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::{fmt, str::FromStr};

/// The hour the late night starts, and the hour it ends, in local time.
pub const NIGHT_FROM: u8 = 23;
pub const NIGHT_UNTIL: u8 = 5;

/// A local calendar day, saved as `YYYY-MM-DD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    year: u16,
    month: u8,
    day: u8,
}

impl Day {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        ((1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day))
            .then_some(Self { year, month, day })
    }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for Day {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const INVALID: &str = "a day is written YYYY-MM-DD";
        let bytes = text.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !text
                .bytes()
                .enumerate()
                .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
        {
            return Err(INVALID);
        }
        let year = text[..4].parse().map_err(|_| INVALID)?;
        let month = text[5..7].parse().map_err(|_| INVALID)?;
        let day = text[8..].parse().map_err(|_| INVALID)?;
        Self::new(year, month, day).ok_or(INVALID)
    }
}

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// A reading of the local clock, to the minute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub day: Day,
    pub hour: u8,
    pub minute: u8,
}

impl LocalTime {
    pub fn new(year: u16, month: u8, day: u8, hour: u8, minute: u8) -> Option<Self> {
        let day = Day::new(year, month, day)?;
        (hour < 24 && minute < 60).then_some(Self { day, hour, minute })
    }

    /// From 23:00 until 05:00: the late night, across midnight.
    pub fn night(self) -> bool {
        self.hour >= NIGHT_FROM || self.hour < NIGHT_UNTIL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u8, minute: u8) -> LocalTime {
        LocalTime::new(2026, 12, 9, hour, minute).unwrap()
    }

    #[test]
    fn the_late_night_runs_from_eleven_across_midnight_until_five() {
        assert!(!at(22, 59).night());
        assert!(at(23, 0).night());
        assert!(at(23, 59).night());
        assert!(at(0, 0).night());
        assert!(at(4, 59).night());
        assert!(!at(5, 0).night());
        assert!(!at(12, 0).night());
        assert!(LocalTime::new(2026, 12, 9, 24, 0).is_none());
        assert!(LocalTime::new(2026, 12, 9, 23, 60).is_none());
    }

    #[test]
    fn a_day_is_written_and_read_back_as_year_month_day() {
        let day = Day::new(2026, 3, 7).unwrap();
        assert_eq!(day.to_string(), "2026-03-07");
        assert_eq!("2026-03-07".parse(), Ok(day));
        assert_eq!(
            "2024-02-29".parse::<Day>().unwrap().to_string(),
            "2024-02-29"
        );
        for text in [
            "2026-02-29",
            "2100-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2026-4-30",
            "2026/04/30",
            "+026-04-30",
            "2026-04-30 ",
            "",
        ] {
            assert!(text.parse::<Day>().is_err(), "{text}");
        }
        // Midnight starts the next calendar day.
        assert_ne!(
            LocalTime::new(2026, 12, 31, 23, 59).unwrap().day,
            LocalTime::new(2027, 1, 1, 0, 0).unwrap().day
        );
    }
}
