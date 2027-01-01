//! Finds the time in a sentence such as "tomorrow at 9 call the library".

use jiff::civil::{Time, Weekday};
use jiff::{ToSpan, ZonedDateTime};

const DAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];

/// The weekday that a word means, also as "fri".
pub(crate) fn weekday(word: &str) -> Option<Weekday> {
    let word = word.to_lowercase();
    let is_day = |name: &str| word.len() >= 3 && name.starts_with(&word);
    DAYS.iter()
        .find(|(name, _)| is_day(name))
        .map(|(_, day)| *day)
}

/// "17:00", "9am" or "9:30pm". A bare "9" only counts after "at".
fn time(word: &str, after_at: bool) -> Option<Time> {
    let word = word.to_lowercase();
    let (digits, half) = match word.strip_suffix("pm") {
        Some(digits) => (digits, Some(12)),
        None => match word.strip_suffix("am") {
            Some(digits) => (digits, Some(0)),
            None => (word.as_str(), None),
        },
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) => (hour, minute.parse().ok()?),
        None if half.is_some() || after_at => (digits, 0),
        None => return None,
    };
    let mut hour: i8 = hour.parse().ok()?;
    if let Some(half) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + half;
    }
    Time::new(hour, minute, 0, 0).ok()
}

/// The time that a sentence names, and the sentence without it.
pub fn find(text: &str, now: &ZonedDateTime) -> Option<(ZonedDateTime, String)> {
    let words: Vec<_> = text.split_whitespace().collect();
    let clean = |n: usize| {
        words
            .get(n)
            .map_or("", |word| word.trim_matches([',', '.', ';']))
    };
    let lower = |n: usize| clean(n).to_lowercase();
    let mut used = vec![false; words.len()];
    let (mut days, mut at, mut exact) = (None, None, None);
    let mut n = 0;
    while n < words.len() {
        let mut took = 1;
        match lower(n).as_str() {
            "in" if exact.is_none() => {
                let count = match lower(n + 1).as_str() {
                    "a" | "an" | "one" => Some(1),
                    count => count
                        .parse::<i64>()
                        .ok()
                        .filter(|count| (1..=10_000).contains(count)),
                };
                let unit = lower(n + 2);
                let span = count.and_then(|count| match unit.trim_end_matches('s') {
                    "min" | "minute" => Some(count.minutes()),
                    "hour" | "h" => Some(count.hours()),
                    "day" => Some(count.days()),
                    "week" => Some(count.weeks()),
                    _ => None,
                });
                match span.and_then(|span| now.checked_add(span).ok()) {
                    Some(then) => (exact, took) = (Some(then), 3),
                    None => took = 0,
                }
            }
            "today" if days.is_none() => days = Some(0),
            "tonight" if days.is_none() => {
                days = Some(0);
                at = at.or(Time::new(20, 0, 0, 0).ok());
            }
            "tomorrow" if days.is_none() => days = Some(1),
            "at" | "on" | "next" => {
                let next = lower(n + 1);
                let is_time = lower(n) == "at" && at.is_none() && time(&next, true).is_some();
                let is_day = days.is_none() && lower(n) != "at" && weekday(&next).is_some();
                if is_time {
                    (at, took) = (time(&next, true), 2);
                } else if !is_day {
                    took = 0;
                }
            }
            word => {
                if let Some(found) = time(word, false).filter(|_| at.is_none()) {
                    at = Some(found);
                } else if let Some(day) = weekday(word).filter(|_| days.is_none()) {
                    let ahead = now.weekday().until(day);
                    days = Some(i64::from(ahead));
                } else {
                    took = 0;
                }
            }
        }
        for used in used.iter_mut().skip(n).take(took) {
            *used = true;
        }
        n += took.max(1);
    }

    let then = match (exact, days, at) {
        (Some(then), _, None) => then,
        (Some(then), _, Some(at)) => then.with().time(at).build().ok()?,
        (None, None, None) => return None,
        (None, days, at) => {
            let at = at.unwrap_or(Time::constant(9, 0, 0, 0));
            let that = |days: i64| {
                let day = now.checked_add(days.days()).ok()?;
                day.with().time(at).build().ok()
            };
            let then = that(days.unwrap_or(0))?;
            match days {
                _ if then > *now => then,
                // "at 8" said at nine means tomorrow, "friday" said on a friday the next one.
                None => that(1)?,
                Some(0)
                    if words
                        .iter()
                        .any(|word| weekday(word.trim_matches(',')).is_some()) =>
                {
                    that(7)?
                }
                Some(_) => return None,
            }
        }
    };
    let rest = words.iter().zip(&used).filter(|(_, used)| !**used);
    let mut rest: Vec<_> = rest.map(|(word, _)| *word).collect();
    let is_filler = |word: &&str| {
        matches!(
            word.to_lowercase().as_str(),
            "to" | "me" | "that" | "remind" | ","
        )
    };
    while rest.first().is_some_and(is_filler) {
        rest.remove(0);
    }
    Some((then, rest.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_sentences_are_understood() {
        // A friday.
        let now: ZonedDateTime = "2026-12-25T10:30:00[Asia/Karachi]".parse().unwrap();
        for (text, when, rest) in [
            ("at 17:00 call home", "2026-12-25T17:00", "call home"),
            ("call home at 9", "2026-12-26T09:00", "call home"),
            (
                "me to submit the report tomorrow at 9:30am",
                "2026-12-26T09:30",
                "submit the report",
            ),
            (
                "in 20 minutes check the oven",
                "2026-12-25T10:50",
                "check the oven",
            ),
            ("in an hour stretch", "2026-12-25T11:30", "stretch"),
            ("on monday at 8pm football", "2026-12-28T20:00", "football"),
            ("Friday, 10:00 dentist", "2027-01-01T10:00", "dentist"),
            ("tonight read in peace", "2026-12-25T20:00", "read in peace"),
            ("in 2 days at 7:15 bins", "2026-12-27T07:15", "bins"),
            ("tomorrow buy 12 eggs", "2026-12-26T09:00", "buy 12 eggs"),
        ] {
            let (then, left) = find(text, &now).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(then.strftime("%Y-%m-%dT%H:%M").to_string(), when, "{text}");
            assert_eq!(left, rest);
        }
        for text in [
            "buy milk",
            "today at 9 too late",
            "look at the 12 files",
            "in peace",
        ] {
            assert!(find(text, &now).is_none(), "{text}");
        }
    }
}
