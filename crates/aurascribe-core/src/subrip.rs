use crate::format::Turn;
use std::fmt::Write;

fn milliseconds(timestamp: &str) -> Option<u64> {
    let mut fields = timestamp.trim().rsplit(':');
    let seconds = fields.next()?;
    let minutes = fields.next()?.parse::<u64>().ok()?;
    let hours = fields.next().unwrap_or("0").parse::<u64>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    let (seconds, fraction) = seconds.split_once(['.', ',']).unwrap_or((seconds, ""));
    let seconds = seconds.parse::<u64>().ok()?;
    if seconds >= 60 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ms = fraction
        .bytes()
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0, |n, b| n * 10 + u64::from(b - b'0'));
    hours
        .checked_mul(60)?
        .checked_add(minutes)?
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)?
        .checked_add(ms)
}

fn stamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Turn boundaries are real when supplied. Within a merged turn we can only
/// estimate cue boundaries, so distribute the words across its time span.
pub(crate) fn render(turns: &[Turn]) -> String {
    let mut out = String::new();
    let mut cursor = 0u64;
    let mut number = 0;
    for turn in turns {
        let words: Vec<_> = turn.text.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let start = turn
            .start
            .as_deref()
            .and_then(milliseconds)
            .unwrap_or(cursor);
        let end = turn
            .end
            .as_deref()
            .and_then(milliseconds)
            .filter(|end| *end > start)
            .unwrap_or_else(|| start.saturating_add(5000));
        let duration = end - start;
        // At most one cue per word and at least one millisecond per cue.
        let count = (words.len() as u64)
            .div_ceil(12)
            .max(duration.div_ceil(6000))
            .min(words.len() as u64)
            .min(duration);
        let speaker = turn
            .speaker
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for i in 0..count {
            let boundary =
                |n: u64| start + (u128::from(duration) * u128::from(n) / u128::from(count)) as u64;
            let index = |n: u64| (words.len() as u128 * u128::from(n) / u128::from(count)) as usize;
            let text = words[index(i)..index(i + 1)].join(" ");
            number += 1;
            writeln!(
                out,
                "{number}\n{} --> {}\n{speaker}: {text}\n",
                stamp(boundary(i)),
                stamp(boundary(i + 1))
            )
            .unwrap();
        }
        cursor = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(start: Option<&str>, end: Option<&str>, text: &str) -> Turn {
        Turn {
            speaker: "Guest".into(),
            text: text.into(),
            start: start.map(str::to_owned),
            end: end.map(str::to_owned),
        }
    }

    #[test]
    fn formats_minutes_hours_and_fractional_seconds() {
        let out = render(&[turn(Some("62:03.25"), Some("1:02:04,007"), "hello")]);
        assert_eq!(out, "1\n01:02:03,250 --> 01:02:04,007\nGuest: hello\n\n");
    }

    #[test]
    fn unclocked_cues_follow_the_preceding_cue() {
        let out = render(&[turn(None, None, "One"), turn(None, None, "Two")]);
        assert!(out.contains("2\n00:00:05,000 --> 00:00:10,000\nGuest: Two"));
        assert!(render(&[turn(Some("00:06"), Some("00:06"), "Three")])
            .contains("00:00:06,000 --> 00:00:11,000"));
    }

    #[test]
    fn splits_a_monologue_without_dropping_words_or_time() {
        let out = render(&[turn(Some("00:00"), Some("00:13"), "A B C D E F")]);
        assert_eq!(out, "1\n00:00:00,000 --> 00:00:04,333\nGuest: A B\n\n2\n00:00:04,333 --> 00:00:08,666\nGuest: C D\n\n3\n00:00:08,666 --> 00:00:13,000\nGuest: E F\n\n");
    }
}
