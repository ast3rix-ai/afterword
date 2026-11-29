//! Pure transcript assembly: words + speaker turns -> sentence-ish segments with speakers.
//!
//! 1. Each word takes the diarization turn it overlaps most; a word in a gap takes the nearest turn
//!    within 1 s, otherwise the previous word's speaker. A lone word whose overlap with its own turn
//!    is weak and whose neighbours agree on another speaker is smoothed to the neighbours.
//! 2. Segments split at speaker changes, language changes, sentence ends, pauses >= 1.5 s, and are
//!    kept <= `max_len` seconds (split at the last comma, else the largest pause).
//! 3. Speaker ids are "S1".."SN" in order of first appearance, display names "Speaker 1".."Speaker N".

use recap_core::{Segment, Transcript, Word};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct TWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// whisper language code of the window this word came from
    pub lang: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    /// diarizer cluster index
    pub speaker: usize,
}

pub const MAX_SEGMENT_SEC: f64 = 20.0;
const PAUSE_SPLIT: f64 = 1.5;
const GAP_REACH: f64 = 1.0;

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

/// Speaker cluster per word (None when there are no turns at all).
pub fn assign_words(words: &[TWord], turns: &[Turn]) -> Vec<Option<usize>> {
    if turns.is_empty() {
        return vec![None; words.len()];
    }
    let mut out: Vec<Option<usize>> = Vec::with_capacity(words.len());
    let mut strength: Vec<f64> = Vec::with_capacity(words.len());
    for w in words {
        // total overlap per speaker (a speaker can have several turns touching one word)
        let mut per: BTreeMap<usize, f64> = BTreeMap::new();
        for t in turns {
            if t.end < w.start - GAP_REACH {
                continue;
            }
            if t.start > w.end + GAP_REACH {
                continue;
            }
            let o = overlap(w.start, w.end, t.start, t.end);
            if o > 0.0 {
                *per.entry(t.speaker).or_default() += o;
            }
        }
        let dur = (w.end - w.start).max(1e-3);
        if let Some((s, o)) = per.into_iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()) {
            out.push(Some(s));
            strength.push(o / dur);
            continue;
        }
        let mid = (w.start + w.end) / 2.0;
        let nearest = turns
            .iter()
            .map(|t| (t, if mid < t.start { t.start - mid } else { mid - t.end }))
            .filter(|(_, d)| *d <= GAP_REACH)
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        out.push(nearest.map(|(t, _)| t.speaker).or_else(|| out.last().copied().flatten()));
        strength.push(0.0);
    }
    // leading words before the first assigned one take the first assigned speaker
    if let Some(first) = out.iter().find_map(|s| *s) {
        for s in out.iter_mut() {
            if s.is_some() {
                break;
            }
            *s = Some(first);
        }
    }
    // smoothing of weakly supported single-word flips
    for i in 1..out.len().saturating_sub(1) {
        if out[i - 1] == out[i + 1] && out[i] != out[i - 1] && strength[i] < 0.5 {
            out[i] = out[i - 1];
        }
    }
    out
}

fn ends_sentence(text: &str) -> bool {
    let t = text.trim_end_matches(['"', '\'', ')', '\u{201D}', '\u{2019}']);
    t.ends_with(['.', '?', '!', '\u{2026}', '\u{3002}', '\u{FF1F}', '\u{FF01}'])
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Group word indices into segments (see module doc). `spk` is per-word speaker.
pub fn split_segments(words: &[TWord], spk: &[Option<usize>], max_len: f64) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for i in 1..=words.len() {
        let boundary = i == words.len()
            || spk[i] != spk[i - 1]
            || words[i].lang != words[i - 1].lang
            || ends_sentence(&words[i - 1].text)
            || words[i].start - words[i - 1].end >= PAUSE_SPLIT;
        if boundary {
            if start < i {
                split_long(words, start..i, max_len, &mut out);
            }
            start = i;
        }
    }
    out
}

fn split_long(words: &[TWord], r: std::ops::Range<usize>, max_len: f64, out: &mut Vec<std::ops::Range<usize>>) {
    if r.len() <= 1 || words[r.end - 1].end - words[r.start].start <= max_len {
        out.push(r);
        return;
    }
    // candidate cut points j (segment ends after word j-1) that keep the head within max_len
    let head_ok = |j: usize| words[j - 1].end - words[r.start].start <= max_len;
    let comma = (r.start + 1..r.end).rev().find(|&j| head_ok(j) && words[j - 1].text.ends_with([',', ';', ':', '\u{2014}']));
    let cut = comma.unwrap_or_else(|| {
        (r.start + 1..r.end)
            .filter(|&j| head_ok(j))
            .max_by(|&a, &b| {
                let ga = words[a].start - words[a - 1].end;
                let gb = words[b].start - words[b - 1].end;
                ga.partial_cmp(&gb).unwrap().then(a.cmp(&b))
            })
            .unwrap_or(r.start + 1)
    });
    out.push(r.start..cut);
    split_long(words, cut..r.end, max_len, out);
}

/// Build the shared-contract transcript. Returns it plus each segment's language.
pub fn build_transcript(language: &str, duration: f64, words: &[TWord], turns: &[Turn]) -> (Transcript, Vec<String>) {
    let spk = assign_words(words, turns);
    let ranges = split_segments(words, &spk, MAX_SEGMENT_SEC);
    let mut ids: BTreeMap<usize, usize> = BTreeMap::new(); // cluster -> 1-based order
    let mut segments = Vec::with_capacity(ranges.len());
    let mut langs = Vec::with_capacity(ranges.len());
    for (n, r) in ranges.into_iter().enumerate() {
        let cluster = spk[r.start].unwrap_or(usize::MAX);
        let next = ids.len() + 1;
        let k = *ids.entry(cluster).or_insert(next);
        let ws: Vec<Word> = words[r.clone()].iter().map(|w| Word { text: w.text.clone(), start: round3(w.start), end: round3(w.end) }).collect();
        let text = ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        segments.push(Segment {
            id: format!("seg_{:04}", n + 1),
            speaker: format!("S{k}"),
            start: ws.first().map(|w| w.start).unwrap_or(0.0),
            end: ws.last().map(|w| w.end).unwrap_or(0.0),
            text,
            words: Some(ws),
            language: None,
        });
        langs.push(words[r.start].lang.clone());
    }
    // Per-segment languages go into the contract only when the meeting really is mixed.
    if langs.iter().any(|l| !l.is_empty() && l != language) {
        for (s, l) in segments.iter_mut().zip(&langs) {
            if !l.is_empty() { s.language = Some(l.clone()); }
        }
    }
    let speakers = ids.values().map(|k| (format!("S{k}"), format!("Speaker {k}"))).collect();
    let duration = duration.max(segments.last().map(|s| s.end).unwrap_or(0.0));
    (Transcript { language: language.to_string(), duration_sec: round3(duration), segments, speakers }, langs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, start: f64, end: f64) -> TWord {
        TWord { text: text.into(), start, end, lang: "en".into() }
    }
    fn t(start: f64, end: f64, speaker: usize) -> Turn {
        Turn { start, end, speaker }
    }

    #[test]
    fn dominant_overlap_wins() {
        let words = [w("hello", 0.0, 1.0), w("there", 1.0, 2.0)];
        let turns = [t(0.0, 0.3, 4), t(0.3, 1.6, 7), t(1.6, 3.0, 4)];
        // word 0: speaker 7 overlaps 0.7 vs 4 overlaps 0.3; word 1: 7 -> 0.6, 4 -> 0.4
        assert_eq!(assign_words(&words, &turns), vec![Some(7), Some(7)]);
    }

    #[test]
    fn gap_words_take_nearest_then_previous() {
        let words = [w("a", 0.0, 0.5), w("b", 1.0, 1.2), w("c", 9.0, 9.5)];
        let turns = [t(0.0, 0.6, 1), t(1.5, 3.0, 2)];
        // b sits in a gap: 0.4 s from turn 1 end, 0.4 s from turn 2 start -> nearest (first min);
        // c is far from everything -> previous word's speaker
        let s = assign_words(&words, &turns);
        assert_eq!(s[0], Some(1));
        assert!(s[1] == Some(1) || s[1] == Some(2));
        assert_eq!(s[2], s[1]);
    }

    #[test]
    fn weak_single_word_flip_is_smoothed() {
        let words = [w("one", 0.0, 1.0), w("two", 1.0, 2.0), w("three", 2.0, 3.0)];
        // "two" is only 40% covered by speaker 2, the rest uncovered
        let turns = [t(0.0, 1.0, 1), t(1.2, 1.6, 2), t(2.0, 3.0, 1)];
        assert_eq!(assign_words(&words, &turns), vec![Some(1), Some(1), Some(1)]);
        // a well-supported interjection survives
        let turns = [t(0.0, 1.0, 1), t(1.0, 2.0, 2), t(2.0, 3.0, 1)];
        assert_eq!(assign_words(&words, &turns), vec![Some(1), Some(2), Some(1)]);
    }

    #[test]
    fn segment_splits_mid_sentence_at_speaker_change() {
        let words = [w("So", 0.0, 0.3), w("what", 0.3, 0.6), w("do", 0.6, 0.8), w("Yes", 0.9, 1.2), w("indeed.", 1.2, 1.6)];
        let turns = [t(0.0, 0.85, 0), t(0.85, 2.0, 1)];
        let (tr, _) = build_transcript("en", 2.0, &words, &turns);
        assert_eq!(tr.segments.len(), 2);
        assert_eq!(tr.segments[0].text, "So what do");
        assert_eq!(tr.segments[0].speaker, "S1");
        assert_eq!(tr.segments[1].text, "Yes indeed.");
        assert_eq!(tr.segments[1].speaker, "S2");
        assert_eq!(tr.speakers.get("S2").map(String::as_str), Some("Speaker 2"));
    }

    #[test]
    fn speakers_numbered_by_first_appearance() {
        let words = [w("a.", 0.0, 1.0), w("b.", 2.0, 3.0), w("c.", 4.0, 5.0)];
        let turns = [t(0.0, 1.0, 5), t(2.0, 3.0, 2), t(4.0, 5.0, 5)];
        let (tr, _) = build_transcript("en", 5.0, &words, &turns);
        let s: Vec<&str> = tr.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(s, vec!["S1", "S2", "S1"]);
        assert_eq!(tr.speakers.len(), 2);
    }

    #[test]
    fn sentences_pauses_and_max_length() {
        let mut words = vec![w("Hi.", 0.0, 0.5), w("How", 0.6, 0.8), w("are", 0.8, 1.0), w("you", 3.0, 3.2)];
        let (tr, _) = build_transcript("en", 4.0, &words, &[]);
        let s: Vec<&str> = tr.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(s, vec!["Hi.", "How are", "you"]); // sentence end, then 2 s pause
        assert!(tr.segments.iter().all(|s| s.speaker == "S1"));
        // 30 s run-on with a comma at 12 s -> split there
        words = (0..60).map(|i| w(if i == 23 { "word," } else { "word" }, i as f64 * 0.5, i as f64 * 0.5 + 0.45)).collect();
        let (tr, _) = build_transcript("en", 30.0, &words, &[]);
        assert!(tr.segments.iter().all(|s| s.end - s.start <= MAX_SEGMENT_SEC + 1e-9));
        assert!(tr.segments[0].text.ends_with("word,"));
        assert_eq!(tr.segments.iter().map(|s| s.words.as_ref().unwrap().len()).sum::<usize>(), 60);
    }

    #[test]
    fn language_change_splits() {
        let mut words = vec![w("Dobre", 0.0, 0.5), w("okay", 0.5, 1.0)];
        words[0].lang = "sk".into();
        let (tr, langs) = build_transcript("sk", 1.0, &words, &[]);
        assert_eq!(tr.segments.len(), 2);
        assert_eq!(langs, vec!["sk", "en"]);
    }
}
