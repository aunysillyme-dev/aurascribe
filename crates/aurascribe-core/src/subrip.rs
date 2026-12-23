use crate::format::{OutputFormat, Turn};
use std::fmt::Write;

pub(crate) fn milliseconds(timestamp: &str) -> Option<u64> {
    let mut fields = timestamp.trim().rsplit(':');
    let seconds = fields.next()?;
    let minutes = fields.next()?.parse::<u64>().ok()?;
    let hours = match fields.next() {
        Some(h) if minutes < 60 => h.parse::<u64>().ok()?,
        Some(_) => return None,
        None => 0,
    };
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

pub(crate) fn stamp(ms: u64, separator: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Keep original annotation boundaries. Estimate subdivisions only when a
/// supplied span is too long or dense for a single cue.
pub(crate) fn render(turns: &[Turn], format: OutputFormat) -> String {
    let webvtt = format == OutputFormat::Vtt;
    let mut out = if webvtt {
        String::from("WEBVTT\n\n")
    } else {
        String::new()
    };
    let separator = if webvtt { '.' } else { ',' };
    let mut cursor = 0u64;
    let mut cues = Vec::new();
    let mut previous_estimate: Option<(u64, u64)> = None;
    let anchors: Vec<_> = turns
        .iter()
        .enumerate()
        .filter_map(|(i, turn)| Some((i, milliseconds(turn.start.as_deref()?)?)))
        .collect();
    for (position, turn) in turns.iter().enumerate() {
        let words: Vec<_> = turn.text.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let known_end = turn.end.as_deref().and_then(milliseconds);
        let known_start = turn.start.as_deref().and_then(milliseconds);
        let mut start = known_start
            .unwrap_or_else(|| cursor.max(known_end.unwrap_or_default().saturating_sub(5000)));
        let end = if let Some(end) = known_end.filter(|end| *end > start) {
            previous_estimate = None;
            end
        } else {
            // Equal rounded starts can share the gap to the next distinct
            // timestamp. Keep real overlapping speech at its supplied start.
            let group = start;
            if let Some((prior, until)) = previous_estimate {
                if group == prior {
                    start = until;
                }
            }
            let first = anchors.partition_point(|&(i, _)| i <= position);
            let next = anchors[first..].iter().find(|&&(_, time)| time > start);
            let span = next.map_or(5000, |&(i, time)| {
                ((time - start) / (i - position) as u64).clamp(1, 5000)
            });
            let until = start.saturating_add(span);
            previous_estimate = Some((group, until));
            until
        };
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
            cues.push((boundary(i), boundary(i + 1), format!("{speaker}: {text}")));
        }
        cursor = cursor.max(end);
    }
    cues.sort_by_key(|cue| cue.0);
    for (i, (start, end, text)) in cues.into_iter().enumerate() {
        let text = if webvtt {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        } else {
            writeln!(out, "{}", i + 1).unwrap();
            text
        };
        writeln!(
            out,
            "{} --> {}\n{text}\n",
            stamp(start, separator),
            stamp(end, separator)
        )
        .unwrap();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(turns: &[Turn]) -> String {
        super::render(turns, OutputFormat::Srt)
    }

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

    #[test]
    fn fallback_does_not_cover_the_next_speaker() {
        for end in [Some("00:06"), Some("bad"), None] {
            let cues = [
                turn(Some("00:06"), end, "Yes"),
                turn(Some("00:07"), Some("00:10"), "Next"),
            ];
            let out = crate::format::render_transcript(
                "T",
                "a.wav",
                "model",
                &cues,
                crate::format::OutputFormat::Srt,
                false,
            )
            .unwrap();
            assert!(out.contains("00:00:06,000 --> 00:00:07,000"));
        }
        assert_eq!(milliseconds("01:75:00"), None);
        assert_eq!(milliseconds("00:60"), None);
        let out = render(&[turn(Some("bad"), Some("10:00"), "Hello")]);
        assert!(out.contains("00:09:55,000 --> 00:10:00,000"));
    }

    #[test]
    fn splits_dense_speech_and_keeps_the_latest_end() {
        let out = render(&[
            turn(
                Some("00:00"),
                Some("00:05"),
                "1 2 3 4 5 6 7 8 9 10 11 12 13",
            ),
            turn(Some("00:02"), Some("00:03"), "Right"),
            turn(None, None, "After"),
        ]);
        assert!(out.contains("3\n00:00:02,500 --> 00:00:05,000"));
        assert!(out.contains("4\n00:00:05,000 --> 00:00:10,000"));
    }

    #[test]
    fn adjacent_short_replies_share_the_available_second() {
        for middle in [Some("00:06"), Some("bad"), None] {
            let out = render(&[
                turn(Some("00:06"), Some("00:06"), "Yes"),
                turn(middle, None, "Right"),
                turn(Some("00:07"), Some("00:10"), "Next"),
            ]);
            assert!(out.contains("00:00:06,000 --> 00:00:06,500"));
            assert!(out.contains("00:00:06,500 --> 00:00:07,000"));
            assert!(out.contains("00:00:07,000 --> 00:00:10,000"));
        }
    }

    #[test]
    fn an_interjection_keeps_its_start_during_a_long_answer() {
        for end in [Some("00:04"), Some("bad"), None] {
            let out = render(&[
                turn(Some("00:00"), Some("00:10"), "Long answer"),
                turn(Some("00:04"), end, "Right"),
                turn(Some("00:10"), Some("00:15"), "Next"),
            ]);
            assert!(out.contains("00:00:04,000 --> 00:00:09,000\nGuest: Right"));
        }
    }
}
