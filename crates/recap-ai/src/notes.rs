//! Meeting notes: prompt, map-reduce over time chunks, strict JSON with one repair, grounding.
use crate::http::{self, LlmRequest, Msg};
use crate::provider::Provider;
use crate::{lang, Error, Result};
use recap_core::{ActionItem, Notes, Transcript};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Options for [`generate_notes`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotesOptions {
    pub provider: Provider,
    /// Output language ("sk", "English", …). `None` = the meeting's language (`transcript.language`).
    #[serde(default)]
    pub language: Option<String>,
    /// Shown in the notes and given to the model for context, e.g. "2026-11-26".
    #[serde(default)]
    pub meeting_date: Option<String>,
    /// Extra participant names the user knows (added to the speakers' display names).
    #[serde(default)]
    pub participants_hint: Vec<String>,
    /// Override the transcript characters per request (default: 24k local, 400k cloud).
    #[serde(default)]
    pub max_chunk_chars: Option<usize>,
    /// Let a local thinking model reason before writing the final notes (Ollama `think`).
    /// Default false: measured on qwen3.5:9b, thinking took 60–220 s instead of ~20 s for a
    /// 4-minute meeting with no clear accuracy gain once the prompt covers negotiations.
    /// Map steps never think.
    #[serde(default)]
    pub thorough: bool,
    /// Extra editor pass that re-checks the notes against the source and polishes grammar.
    /// Default false (small gain with 9B local models for ~+20 s).
    #[serde(default)]
    pub review: bool,
}


impl NotesOptions {
    pub fn new(provider: Provider) -> Self {
        Self { provider, language: None, meeting_date: None, participants_hint: vec![], max_chunk_chars: None, thorough: false, review: false }
    }
}

/// Progress events for the UI ("Writing notes · part 2 of 5").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum NotesProgress {
    /// Reading part `index` (1-based) of `total` (only for long meetings).
    Part { index: usize, total: usize },
    /// Writing the final notes; `tokens` grows while the model streams.
    Writing { tokens: usize },
    /// The first answer was unusable; asking the model once to fix it.
    Repairing,
    /// Checking the draft against the transcript and polishing the language.
    Reviewing,
}

// ---------------------------------------------------------------- transcript formatting

#[derive(Debug, Clone, PartialEq)]
pub struct Line { pub start: f64, pub end: f64, pub speaker: String, pub text: String }

pub fn fmt_time(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// Display name for a speaker id (falls back to the id, e.g. "Speaker 3").
pub fn speaker_name(t: &Transcript, id: &str) -> String {
    t.speakers.get(id).filter(|s| !s.trim().is_empty()).cloned().unwrap_or_else(|| id.to_string())
}

/// Transcript as lines, consecutive segments of one speaker merged (gap < 3 s, < 1500 chars).
pub fn transcript_lines(t: &Transcript) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    for s in &t.segments {
        let text = s.text.trim();
        if text.is_empty() { continue; }
        let name = speaker_name(t, &s.speaker);
        if let Some(last) = out.last_mut() {
            if last.speaker == name && s.start - last.end < 3.0 && last.text.len() + text.len() < 1500 {
                last.text.push(' ');
                last.text.push_str(text);
                last.end = s.end;
                continue;
            }
        }
        out.push(Line { start: s.start, end: s.end, speaker: name, text: text.to_string() });
    }
    out
}

pub fn render_line(l: &Line) -> String { format!("[{}] {}: {}", fmt_time(l.start), l.speaker, l.text) }

/// A time-ordered slice of the transcript that fits one request.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk { pub start: f64, pub end: f64, pub text: String }

/// Split lines into chunks of at most ~`max_chars` (by time, never reordering). The last line of
/// a chunk is repeated at the start of the next one for continuity when it is short. A single
/// line longer than `max_chars` is split at word boundaries.
pub fn chunk_lines(lines: &[Line], max_chars: usize) -> Vec<Chunk> {
    let max_chars = max_chars.max(400);
    // explode over-long lines first
    let mut ls: Vec<Line> = vec![];
    for l in lines {
        let r = render_line(l);
        if r.len() <= max_chars { ls.push(l.clone()); continue; }
        let mut cur = String::new();
        let budget = max_chars.saturating_sub(l.speaker.len() + 12);
        for w in l.text.split_whitespace() {
            if !cur.is_empty() && cur.len() + w.len() + 1 > budget {
                ls.push(Line { text: std::mem::take(&mut cur), ..l.clone() });
            }
            if !cur.is_empty() { cur.push(' '); }
            cur.push_str(w);
        }
        if !cur.is_empty() { ls.push(Line { text: cur, ..l.clone() }); }
    }
    let mut chunks = vec![];
    let mut cur: Vec<String> = vec![];
    let (mut start, mut end, mut len) = (0.0, 0.0, 0usize);
    let mut prev: Option<&Line> = None;
    for l in &ls {
        let r = render_line(l);
        if !cur.is_empty() && len + r.len() + 1 > max_chars {
            chunks.push(Chunk { start, end, text: cur.join("\n") });
            cur.clear();
            len = 0;
            if let Some(p) = prev {
                let pr = render_line(p);
                if pr.len() < 400 && pr.len() + r.len() < max_chars { len += pr.len() + 1; cur.push(pr); start = p.start; }
            }
        }
        if cur.is_empty() { start = l.start; }
        len += r.len() + 1;
        end = l.end;
        cur.push(r);
        prev = Some(l);
    }
    if !cur.is_empty() { chunks.push(Chunk { start, end, text: cur.join("\n") }); }
    chunks
}

// ---------------------------------------------------------------- schema and parsing

fn item_schema() -> Value {
    json!({"type": "object", "properties": {"text": {"type": "string"}, "owner": {"type": "string"}, "due": {"type": "string"}},
        "required": ["text", "owner", "due"], "additionalProperties": false})
}

/// JSON Schema the model must follow (`with_title` false for map-step partials).
pub fn notes_schema(with_title: bool) -> Value {
    // Property order matters for constrained decoders (Ollama/llama.cpp follow it): details
    // first, then the summary and the title written from them (needs serde_json `preserve_order`).
    let list = json!({"type": "array", "items": {"type": "string"}});
    let mut props = serde_json::Map::new();
    props.insert("actionItems".into(), json!({"type": "array", "items": item_schema()}));
    props.insert("decisions".into(), list.clone());
    if !with_title { props.insert("proposals".into(), list.clone()); }
    props.insert("keyPoints".into(), list.clone());
    props.insert("openQuestions".into(), list);
    props.insert("summary".into(), json!({"type": "string"}));
    let mut req = vec!["actionItems", "decisions", "keyPoints", "openQuestions", "summary"];
    if !with_title { req.insert(2, "proposals"); }
    if with_title { props.insert("title".into(), json!({"type": "string"})); req.push("title"); }
    json!({"type": "object", "properties": props, "required": req, "additionalProperties": false})
}

/// What the model returns (before grounding).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<DraftItem>,
    pub open_questions: Vec<String>,
    /// Map steps only: offers and suggestions not (yet) agreed in that part.
    pub proposals: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DraftItem { pub text: String, pub owner: String, pub due: String }

/// Pull the JSON object out of a model answer: strips `<think>` blocks and code fences, takes the
/// outermost `{…}`, removes trailing commas.
pub fn extract_json(raw: &str) -> std::result::Result<Value, String> {
    let mut s = raw.to_string();
    while let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b < a { break; }
        s.replace_range(a..b + "</think>".len(), "");
    }
    let start = s.find('{').ok_or("no JSON object in the answer")?;
    let end = s.rfind('}').ok_or("the JSON object is not closed (answer cut off?)")?;
    if end < start { return Err("no complete JSON object in the answer".into()); }
    let body = &s[start..=end];
    match serde_json::from_str::<Value>(body) {
        Ok(v) => Ok(v),
        Err(e) => {
            let fixed = strip_trailing_commas(body);
            serde_json::from_str::<Value>(&fixed).map_err(|_| format!("invalid JSON: {e}"))
        }
    }
}

fn strip_trailing_commas(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut in_str, mut esc) = (false, false);
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if in_str {
            out.push(c);
            if esc { esc = false } else if c == '\\' { esc = true } else if c == '"' { in_str = false }
            continue;
        }
        if c == '"' { in_str = true; }
        if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) { continue; }
        }
        out.push(c);
    }
    out
}

fn field<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let o = v.as_object()?;
    for n in names {
        if let Some(x) = o.get(*n) { return Some(x); }
    }
    // case/underscore-insensitive fallback
    let norm = |s: &str| s.to_lowercase().replace(['_', ' ', '-'], "");
    let want: Vec<String> = names.iter().map(|n| norm(n)).collect();
    o.iter().find(|(k, _)| want.contains(&norm(k))).map(|(_, x)| x)
}

fn clean(s: &str) -> String {
    let t = s.trim().trim_start_matches(|c: char| matches!(c, '-' | '•' | '*' | '–' | '·') || c.is_whitespace());
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => clean(s),
        Value::Object(_) => field(v, &["text", "task", "description", "item", "point"]).map(as_text).unwrap_or_default(),
        Value::Null => String::new(),
        other => clean(&other.to_string()),
    }
}

fn list(v: &Value, names: &[&str]) -> Vec<String> {
    match field(v, names) {
        Some(Value::Array(a)) => a.iter().map(as_text).filter(|s| !s.is_empty()).collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => {
            s.lines().map(clean).filter(|s| !s.is_empty()).collect()
        }
        _ => vec![],
    }
}

fn items_of(v: &Value) -> Vec<DraftItem> {
    match field(v, &["actionItems", "action_items", "tasks", "actions"]) {
        Some(Value::Array(a)) => a.iter().filter_map(|x| {
            let text = as_text(x);
            if text.is_empty() { return None; }
            let get = |names: &[&str]| field(x, names).map(as_text).unwrap_or_default();
            Some(DraftItem { text, owner: get(&["owner", "assignee", "who", "responsible"]), due: get(&["due", "deadline", "dueDate", "when"]) })
        }).collect(),
        _ => vec![],
    }
}

/// Lenient structural parse (accepts snake_case keys, string items, list-as-text) + validation.
pub fn parse_draft(raw: &str, need_title: bool) -> std::result::Result<Draft, String> {
    let v = extract_json(raw)?;
    if !v.is_object() { return Err("the answer is not a JSON object".into()); }
    let summary = match field(&v, &["summary"]) {
        Some(Value::Array(a)) => a.iter().map(as_text).collect::<Vec<_>>().join(" "),
        Some(x) => as_text(x),
        None => String::new(),
    };
    let items = items_of(&v);
    let d = Draft {
        title: field(&v, &["title"]).map(as_text).unwrap_or_default(),
        summary,
        key_points: list(&v, &["keyPoints", "key_points"]),
        decisions: list(&v, &["decisions"]),
        action_items: items,
        open_questions: list(&v, &["openQuestions", "open_questions", "questions"]),
        proposals: list(&v, &["proposals", "offers", "suggestions"]),
    };
    if d.summary.is_empty() { return Err("\"summary\" is missing or empty".into()); }
    if need_title && d.title.is_empty() { return Err("\"title\" is missing or empty".into()); }
    Ok(d)
}

// ---------------------------------------------------------------- grounding

const PLACEHOLDERS: &[&str] = &["", "-", "–", "n/a", "na", "none", "unknown", "tbd", "not stated", "not specified", "nobody",
    "neuvedené", "neurčené", "nikto", "žiadny", "nie je uvedené", "neuvedeno", "nikdo", "keine", "null", "?"];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// Same word allowing inflection: equal, or both ≥ 4 letters sharing a prefix of
/// min(4, shorter length − 1) letters (Slovak "Tomáš"/"Tomášovi", "piatok"/"piatku", "Jana"/"Jany").
fn word_match(a: &str, b: &str) -> bool {
    if a == b { return true; }
    let m = a.chars().count().min(b.chars().count());
    if m < 4 { return false; }
    let common = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    common >= 4.min(m - 1)
}

/// Keep an owner only if it names a participant or a person mentioned in the transcript.
/// A participant match returns the participant's display name.
pub fn ground_owner(owner: &str, participants: &[String], transcript_words: &[String]) -> Option<String> {
    let o = owner.trim();
    if PLACEHOLDERS.contains(&o.to_lowercase().as_str()) { return None; }
    let ow: Vec<String> = words(o).into_iter().filter(|w| w.chars().count() >= 3 || w.chars().all(|c| c.is_ascii_digit())).collect();
    if ow.is_empty() { return None; }
    // exact display name (covers generic labels like "Speaker 3")
    if let Some(p) = participants.iter().find(|p| p.to_lowercase() == o.to_lowercase()) { return Some(p.clone()); }
    let hits: Vec<&String> = participants.iter().filter(|p| {
        let pw = words(p);
        ow.iter().filter(|w| !w.chars().all(|c| c.is_ascii_digit())).any(|w| pw.iter().any(|x| word_match(w, x)))
    }).collect();
    if hits.len() == 1 { return Some(hits[0].clone()); }
    if hits.len() > 1 { return Some(o.to_string()); }
    // a person named in the conversation but not a speaker ("our accountant Jana")
    if ow.iter().all(|w| transcript_words.iter().any(|t| word_match(w, t))) { return Some(o.to_string()); }
    None
}

/// Keep a deadline only if its wording or its numbers occur in the transcript (catches invented
/// dates such as "ASAP" or "2026-12-15" when nobody said it).
pub fn ground_due(due: &str, transcript_words: &[String]) -> Option<String> {
    let d = due.trim();
    if PLACEHOLDERS.contains(&d.to_lowercase().as_str()) { return None; }
    let ws = words(d);
    let alpha: Vec<&String> = ws.iter().filter(|w| w.chars().count() >= 4 && !w.chars().all(|c| c.is_ascii_digit())).collect();
    let nums: Vec<&String> = ws.iter().filter(|w| w.chars().all(|c| c.is_ascii_digit())).collect();
    if alpha.iter().any(|w| transcript_words.iter().any(|t| word_match(w, t))) { return Some(d.to_string()); }
    if alpha.is_empty() && !nums.is_empty() && nums.iter().all(|n| transcript_words.iter().any(|t| t == *n)) { return Some(d.to_string()); }
    None
}

fn participants_of(t: &Transcript, hint: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in &t.segments {
        let n = speaker_name(t, &s.speaker);
        if !s.text.trim().is_empty() && !out.contains(&n) { out.push(n); }
    }
    for h in hint {
        let h = h.trim();
        if !h.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(h)) { out.push(h.to_string()); }
    }
    out
}

fn dedupe(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|s| seen.insert(words(s).join(" "))).collect()
}

/// Turn a validated draft into [`Notes`]: deterministic participants/date/language/model,
/// grounded owners and deadlines, stable action-item ids, duplicates removed.
pub fn finalize(d: Draft, t: &Transcript, opts: &NotesOptions, lang_code: &str) -> Notes {
    let participants = participants_of(t, &opts.participants_hint);
    let mut tw: Vec<String> = t.segments.iter().flat_map(|s| words(&s.text)).collect();
    tw.extend(opts.participants_hint.iter().flat_map(|h| words(h)));
    tw.sort();
    tw.dedup();
    let mut seen = std::collections::HashSet::new();
    let action_items = d.action_items.into_iter()
        .filter(|a| seen.insert(words(&a.text).join(" ")))
        .enumerate()
        .map(|(i, a)| ActionItem {
            id: format!("a{}", i + 1),
            owner: ground_owner(&a.owner, &participants, &tw),
            due: ground_due(&a.due, &tw),
            text: a.text,
            done: false,
        }).collect();
    Notes {
        title: d.title,
        date: opts.meeting_date.clone().unwrap_or_default(),
        participants,
        summary: d.summary,
        key_points: dedupe(d.key_points),
        decisions: dedupe(d.decisions),
        action_items,
        open_questions: dedupe(d.open_questions),
        language: lang_code.to_string(),
        model: opts.provider.model.clone(),
    }
}

// ---------------------------------------------------------------- prompts

fn style_hint(code: &str) -> &'static str {
    match code {
        "sk" => "Write the way formal Slovak business minutes are written (spisovná slovenčina, correct diacritics and declension). Action items start with an infinitive, e.g. \"Poslať zmluvu a zálohovú faktúru\".",
        "cs" => "Write the way formal Czech business minutes are written (spisovná čeština). Action items start with an infinitive, e.g. \"Poslat smlouvu a zálohovou fakturu\".",
        "en" => "Use clear, neutral business English. Action items start with an imperative verb, e.g. \"Send the contract and the deposit invoice\".",
        "de" => "Schreibe wie ein formelles deutsches Protokoll. Aufgaben beginnen mit einem Infinitiv am Ende, z. B. \"Vertrag und Anzahlungsrechnung senden\".",
        _ => "Action items start with a verb.",
    }
}

fn rules(lang_name: &str, code: &str) -> String {
    format!(r#"Write every text value in {lang_name}. {style}
Keep names of people, companies and products exactly as spoken. Write amounts, percentages, times and dates with digits (for example 7 900 €, 30 %, 10:00), never spelled out.

Accuracy rules (most important):
- Use only what was said in the transcript. Never add facts, numbers, names, dates or commitments that were not said.
- Refer to people only by names that appear in the transcript. A generic label such as "Speaker 2" is an unknown person: use that label.
- A proposal nobody agreed to is not a decision. Follow negotiations to the end: offers, alternatives and suggestions that were rejected or not taken up are not decisions and change nothing. Estimates ("probably six weeks") are key points, not decisions. Something left open or still to be confirmed is an open question.
- When a figure, date or scope changed during the meeting, report the final agreed version. Do not add a year, weekday or date that was not said.
- Write natural sentences with people as the subject ("Martina confirmed …"); never "the party X", "the speaker" or "the client side".
- Be complete: someone who missed the meeting must learn every agreement, figure, date and task from your notes.
- Do not write meta-commentary (no "the transcript says", no notes about missing information)."#,
        style = style_hint(code))
}

fn field_rules() -> &'static str {
    r#"Fields:
- actionItems: every concrete task someone committed to, including small ones (sending an invitation, asking someone). text: what exactly will be done. owner: the name of the person who will do it, as in the transcript, or "" if nobody was named. due: the deadline in the words used in the meeting (for example "by Friday", "next Wednesday"), or "" if no deadline was stated. Never guess an owner or a deadline.
- decisions: every agreement reached, one complete sentence each, including its conditions (for example "if signed by …"). Check for agreements on: scope (what is in and what is out or postponed), price and payment terms, deadlines and launch dates, recurring meetings, responsibilities. Anything still to be confirmed belongs in openQuestions, not here. Empty list only if nothing was agreed.
- keyPoints: 4–8 short, self-contained statements of the other important facts, needs, constraints, risks and figures discussed. Do not repeat the decisions.
- openQuestions: everything that still has to be found out, confirmed or decided later (including items deliberately left for later), each as a short question, adding who will find out if that was said (e.g. "Is X needed? (Martina will ask the accountant)"). Empty list if none.
- summary: 3–6 sentences of flowing prose in the past tense: who met and why, the main outcomes (scope, dates, money, agreements) and what happens next. No lists.
- title: specific, 3–8 words, names the subject (client, project or topic). No date, no words like "Meeting notes" or "Minutes"."#
}

/// Literal JSON shape shown to the model. Needed where the schema is not enforced (Ollama ignores
/// `format` when `think` is false — seen on 0.24 with qwen3.5; Gemini; LM Studio fallback).
fn shape(with_title: bool) -> String {
    format!(r#"{{"actionItems": [{{"text": "…", "owner": "… or empty", "due": "… or empty"}}], "decisions": ["…"], {}"keyPoints": ["…"], "openQuestions": ["…"], "summary": "…"{}}}"#,
        if with_title { "" } else { r#""proposals": ["…"], "# },
        if with_title { r#", "title": "…""# } else { "" })
}

fn system_final(lang_name: &str, code: &str) -> String {
    format!("You are an expert executive assistant. You write meeting minutes that professionals send to clients and colleagues without editing.\n\n{}\n\n{}\n\nReturn only one JSON object, exactly in this shape (every action item is an object with text, owner and due):\n{}",
        rules(lang_name, code), field_rules(), shape(true))
}

fn system_partial(lang_name: &str, code: &str) -> String {
    format!("You are an expert executive assistant taking notes on one part of a longer meeting. Capture everything that matters from this part so the final minutes can be written from your notes alone.\n\n{}\n\nFields:
- actionItems: every task someone committed to in this part (text; owner or \"\"; due or \"\" — as stated, never guessed). Include small commitments.
- decisions: only what the people explicitly agreed to in this part (someone proposed it and the others accepted, or it was confirmed): scope, price and payment, dates, meetings, responsibilities, with the agreed figures. Usually 0–3 per part.
- proposals: offers, suggestions, ideas, price quotes and plans that were discussed but not clearly agreed in this part, each with who proposed it. A later part may still accept them.
- keyPoints: the other important facts, needs, problems, constraints and figures (each figure with what it means, e.g. \"the old system costs about 300 € a month\"). 4–10 items.
- openQuestions: what is still unknown, unresolved or to be checked at the end of this part, as short questions, with who will find out if that was said.
- summary: 2–4 sentences on what this part covered and concluded.\n\nReturn only one JSON object, exactly in this shape (every action item is an object with text, owner and due):\n{}",
        rules(lang_name, code), shape(false))
}

fn header(opts: &NotesOptions, participants: &[String], meeting_lang: &str) -> String {
    let mut h = String::new();
    if let Some(d) = opts.meeting_date.as_deref().filter(|d| !d.is_empty()) { h.push_str(&format!("Meeting date: {d}\n")); }
    h.push_str(&format!("Participants (speakers): {}\n", participants.join(", ")));
    h.push_str(&format!("Spoken language: {meeting_lang}\n"));
    h
}

fn render_partials(parts: &[(f64, f64, Draft)]) -> String {
    let mut s = String::new();
    for (i, (a, b, d)) in parts.iter().enumerate() {
        s.push_str(&format!("### Part {} ({}–{})\nSummary: {}\n", i + 1, fmt_time(*a), fmt_time(*b), d.summary));
        let sec = |s: &mut String, t: &str, v: &[String]| if !v.is_empty() { s.push_str(&format!("{t}:\n")); for x in v { s.push_str(&format!("- {x}\n")); } };
        sec(&mut s, "Key points", &d.key_points);
        sec(&mut s, "Decisions", &d.decisions);
        sec(&mut s, "Proposals (not agreed in this part)", &d.proposals);
        if !d.action_items.is_empty() {
            s.push_str("Action items:\n");
            for a in &d.action_items {
                s.push_str(&format!("- {} | owner: {} | due: {}\n", a.text, if a.owner.is_empty() { "\"\"" } else { &a.owner }, if a.due.is_empty() { "\"\"" } else { &a.due }));
            }
        }
        sec(&mut s, "Open questions", &d.open_questions);
        s.push('\n');
    }
    s
}

fn num_ctx_for(chars: usize, out_tokens: u32) -> u32 {
    // Slovak/Czech tokenise at ~3 chars/token; add the system prompt and the answer.
    let need = (chars / 3) as u32 + 1200 + out_tokens;
    let need = need + need / 8;
    need.div_ceil(2048).clamp(4, 16) * 2048
}

// ---------------------------------------------------------------- generation

#[allow(clippy::too_many_arguments)]
async fn ask_draft(p: &Provider, system: String, user: String, need_title: bool, lang_code: &str, lang_name: &str,
    out_tokens: u32, think: bool, progress: &mut (dyn FnMut(NotesProgress) + Send), report_tokens: bool) -> Result<Draft> {
    let mut req = LlmRequest::new(system, vec![Msg::user(user.clone())]);
    req.think = think;
    req.json_schema = Some(notes_schema(need_title));
    // thinking tokens count against Ollama's num_predict: leave room for them
    req.max_tokens = if think { out_tokens + 8000 } else { out_tokens };
    req.num_ctx = Some(num_ctx_for(req.system.len() + user.len(), req.max_tokens));
    let mut raw = String::new();
    for _ in 0..2 {
        let mut n = 0usize;
        raw = http::complete(p, &req, &mut |_t: &str| {
            n += 1;
            if report_tokens && n.is_multiple_of(16) { progress(NotesProgress::Writing { tokens: n }); }
        }).await?;
        if !raw.trim().is_empty() { break; }
        // Empty answer (a thinking model can spend its whole budget thinking): retry once, direct.
        req.think = false;
        req.max_tokens = out_tokens;
    }
    if raw.trim().is_empty() { return Err(Error::Parse("the model returned an empty answer".into())); }
    debug_dump("draft", &raw);
    let problem = match parse_draft(&raw, need_title) {
        Ok(d) => {
            let sample = format!("{} {} {}", d.summary, d.key_points.join(" "), d.decisions.join(" "));
            if lang::looks_like(&sample, lang_code) { return Ok(d); }
            format!("the text is not written in {lang_name}; every text value must be in {lang_name}")
        }
        Err(e) => e,
    };
    // one repair round
    progress(NotesProgress::Repairing);
    let mut fix = LlmRequest::new(
        format!("You fix JSON produced by another assistant. Return only the corrected, complete JSON object in exactly this shape:
{}
All text values in {lang_name}. Keep the content; do not add facts.", shape(need_title)),
        vec![Msg::user(format!("Problem: {problem}.\n\nAnswer to fix:\n{}", http::truncate(&raw, 60_000)))]);
    fix.json_schema = Some(notes_schema(need_title));
    fix.max_tokens = out_tokens;
    fix.num_ctx = Some(num_ctx_for(raw.len() + 2000, out_tokens));
    let raw2 = http::complete(p, &fix, &mut |_t: &str| {}).await?;
    debug_dump("repair", &raw2);
    let d = parse_draft(&raw2, need_title).map_err(|e| Error::Parse(format!("{e} (after one repair attempt)")))?;
    Ok(d)
}

fn draft_json(d: &Draft) -> Value {
    json!({"actionItems": d.action_items.iter().map(|a| json!({"text": a.text, "owner": a.owner, "due": a.due})).collect::<Vec<_>>(),
        "decisions": d.decisions, "keyPoints": d.key_points, "openQuestions": d.open_questions, "summary": d.summary, "title": d.title})
}

/// Editor pass: fact-check against the source and polish the language. Falls back to the draft
/// when the edit is unusable or drops content.
async fn review(p: &Provider, head: &str, source: &str, d: Draft, code: &str, name: &str) -> Draft {
    let system = format!("You are a meticulous editor of meeting minutes written in {name}. You receive the source and a draft of the minutes as JSON, and return the corrected minutes as JSON in exactly the same shape.\n\n\
        1. Check every statement against the source. Correct or remove anything the source does not support, and anything presented as agreed, needed or certain that is actually still open (that belongs in openQuestions).\n\
        2. Fix grammar, spelling, declension and word choice so every sentence reads as polished, native {name} business writing. {}\n\
        3. Keep every correct item, owner and deadline. Do not add facts. Do not shorten correct sentences.\n\n\
        Return only the JSON object.", style_hint(code));
    let user = format!("{head}\n{source}\n\nDraft minutes:\n{}", serde_json::to_string_pretty(&draft_json(&d)).unwrap_or_default());
    let mut req = LlmRequest::new(system, vec![Msg::user(user)]);
    req.json_schema = Some(notes_schema(true));
    req.max_tokens = 3500;
    req.temperature = Some(0.1);
    req.num_ctx = Some(num_ctx_for(req.system.len() + req.messages[0].content.len(), 3500));
    let Ok(raw) = http::complete(p, &req, &mut |_t: &str| {}).await else { return d };
    debug_dump("review", &raw);
    match parse_draft(&raw, true) {
        Ok(r) if accept_review(&d, &r, code) => r,
        _ => d,
    }
}

/// The edit may fix and move items but must not silently drop content or switch language.
pub fn accept_review(before: &Draft, after: &Draft, code: &str) -> bool {
    let n = |d: &Draft| d.key_points.len() + d.decisions.len() + d.open_questions.len();
    after.action_items.len() >= before.action_items.len()
        && n(after) * 4 >= n(before) * 3
        && after.summary.len() * 2 >= before.summary.len()
        && lang::looks_like(&format!("{} {}", after.summary, after.decisions.join(" ")), code)
}

/// Developer aid: with `RECAP_DEBUG_DIR` set, raw model answers are written there (never keys).
fn debug_dump(kind: &str, raw: &str) {
    if let Ok(dir) = std::env::var("RECAP_DEBUG_DIR") {
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{ts}-{kind}.txt")), raw);
    }
}

// ---------------------------------------------------------------- long meetings: consolidation

/// Partial notes of one stretch of the meeting, rendered with its time range for a reduce prompt.
fn render_section(parts: &[(f64, f64, Draft)], title: &str, pick: impl Fn(&Draft) -> Vec<String>) -> String {
    let mut s = String::new();
    for (i, (a, b, d)) in parts.iter().enumerate() {
        let v = pick(d);
        if v.is_empty() { continue; }
        s.push_str(&format!("Part {} ({}–{}) {title}:\n", i + 1, fmt_time(*a), fmt_time(*b)));
        for x in v { s.push_str(&format!("- {x}\n")); }
    }
    if s.is_empty() { format!("{title}: none\n") } else { s }
}

fn item_line(a: &DraftItem) -> String {
    let or = |x: &str| if x.is_empty() { "\"\"".to_string() } else { x.to_string() };
    format!("{} | owner: {} | due: {}", a.text, or(&a.owner), or(&a.due))
}

/// Near-duplicate test for list items (same content words, ignoring order and short words).
pub fn similar(a: &str, b: &str) -> bool {
    let set = |s: &str| words(s).into_iter().filter(|w| w.chars().count() > 3 || w.chars().all(|c| c.is_ascii_digit())).collect::<std::collections::BTreeSet<_>>();
    let (x, y) = (set(a), set(b));
    if x.is_empty() || y.is_empty() { return x == y; }
    let inter = x.iter().filter(|w| y.iter().any(|v| word_match(w, v))).count();
    inter * 10 >= x.len().max(y.len()) * 7
}

/// Drop items that repeat an earlier one (keeps the first, which is usually the fuller wording
/// only when it is not shorter: the longer of two near-duplicates wins).
pub fn dedupe_similar(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for x in v {
        match out.iter().position(|o| similar(o, &x)) {
            Some(i) => { if x.len() > out[i].len() { out[i] = x; } }
            None => out.push(x),
        }
    }
    out
}

/// One JSON request with a fixed shape, validated by `check`, repaired once.
#[allow(clippy::too_many_arguments)]
async fn ask_obj(p: &Provider, system: String, user: String, schema: Value, shape: &str, out_tokens: u32, lang_code: &str, lang_name: &str,
    check: impl Fn(&Value) -> std::result::Result<String, String>) -> Result<Value> {
    let mut req = LlmRequest::new(system, vec![Msg::user(user)]);
    req.json_schema = Some(schema.clone());
    req.max_tokens = out_tokens;
    req.temperature = Some(0.1);
    req.num_ctx = Some(num_ctx_for(req.system.len() + req.messages[0].content.len(), out_tokens));
    let raw = http::complete(p, &req, &mut |_t: &str| {}).await?;
    debug_dump("consolidate", &raw);
    let problem = match extract_json(&raw).and_then(|v| check(&v).map(|sample| (v, sample))) {
        Ok((v, sample)) if sample.trim().is_empty() || lang::looks_like(&sample, lang_code) => return Ok(v),
        Ok(_) => format!("the text is not written in {lang_name}"),
        Err(e) => e,
    };
    let mut fix = LlmRequest::new(format!("You fix JSON produced by another assistant. Return only the corrected, complete JSON object in exactly this shape:\n{shape}\nAll text values in {lang_name}. Keep the content; do not add facts."),
        vec![Msg::user(format!("Problem: {problem}.\n\nAnswer to fix:\n{}", http::truncate(&raw, 60_000)))]);
    fix.json_schema = Some(schema);
    fix.max_tokens = out_tokens;
    fix.num_ctx = Some(num_ctx_for(raw.len() + 2000, out_tokens));
    let raw2 = http::complete(p, &fix, &mut |_t: &str| {}).await?;
    debug_dump("consolidate-repair", &raw2);
    let v = extract_json(&raw2).map_err(|e| Error::Parse(format!("{e} (after one repair attempt)")))?;
    check(&v).map_err(|e| Error::Parse(format!("{e} (after one repair attempt)")))?;
    Ok(v)
}

fn obj_schema(fields: &[(&str, Value)]) -> Value {
    let mut props = serde_json::Map::new();
    for (k, v) in fields { props.insert((*k).into(), v.clone()); }
    json!({"type": "object", "properties": props, "required": fields.iter().map(|f| f.0).collect::<Vec<_>>(), "additionalProperties": false})
}

/// Final notes of a long meeting from its per-part notes, in three focused requests that a small
/// local model handles far better than one big one:
/// 1. outcomes: decisions (only what was finally agreed) and action items, deduplicated;
/// 2. facts: key points and every question still open (given the decisions, so answered ones go);
/// 3. summary and title, written from 1 and 2.
async fn consolidate(p: &Provider, head: &str, parts: &[(f64, f64, Draft)], code: &str, name: &str,
    progress: &mut (dyn FnMut(NotesProgress) + Send)) -> Result<Draft> {
    let arr = json!({"type": "array", "items": {"type": "string"}});
    let rules = rules(name, code);
    let n = parts.len();

    // 1. outcomes
    let src = format!("{}\n{}\n{}",
        render_section(parts, "agreed", |d| d.decisions.clone()),
        render_section(parts, "proposed, not agreed in that part", |d| d.proposals.clone()),
        render_section(parts, "action items (text | owner | due)", |d| d.action_items.iter().map(item_line).collect()));
    let shape_a = r#"{"decisions": ["…"], "actionItems": [{"text": "…", "owner": "… or empty", "due": "… or empty"}]}"#;
    let system = format!("You are an expert executive assistant writing the final minutes of a long meeting from notes taken on its {n} consecutive parts.\n\n{rules}\n\n\
        Task: write the final decisions and action items of the whole meeting.\n\
        - decisions: only what was finally agreed. Merge items that describe the same agreement into one complete sentence with all its agreed terms (amounts, payment terms such as deposits, instalments and invoicing, dates, conditions). A proposal becomes a decision only if a later part shows it was accepted; when terms changed, keep only the final ones. Leave out ideas, plans, opinions, estimates and offers nobody accepted. Usually 3–8 items; fewer is better than invented ones.\n\
        - actionItems: every distinct task someone committed to, once each (merge duplicates, keep the most specific wording). owner and due only as stated in the notes, else \"\".\n\n\
        Return only one JSON object in exactly this shape:\n{shape_a}");
    let schema_a = obj_schema(&[("decisions", arr.clone()), ("actionItems", json!({"type": "array", "items": item_schema()}))]);
    let user = format!("{head}\n{src}\nWrite the final decisions and action items as JSON in {name}.");
    let a = ask_obj(p, system, user, schema_a, shape_a, 2500, code, name, |v| {
        if !v.is_object() { return Err("the answer is not a JSON object".into()); }
        Ok(list(v, &["decisions"]).join(" "))
    }).await?;
    let decisions = dedupe_similar(list(&a, &["decisions"]));
    let mut seen = std::collections::HashSet::new();
    let mut action_items: Vec<DraftItem> = items_of(&a).into_iter().filter(|x| seen.insert(words(&x.text).join(" "))).collect();
    // near-duplicates: keep the more specific one
    let mut i = 0;
    while i < action_items.len() {
        if let Some(j) = (0..i).find(|&j| similar(&action_items[j].text, &action_items[i].text)) {
            let x = action_items.remove(i);
            let y = &mut action_items[j];
            if x.text.len() > y.text.len() { y.text = x.text; }
            if y.owner.is_empty() { y.owner = x.owner; }
            if y.due.is_empty() { y.due = x.due; }
        } else { i += 1; }
    }
    progress(NotesProgress::Writing { tokens: 1 });

    // 2. facts and open questions
    let mut decided = String::new();
    for d in &decisions { decided.push_str(&format!("- {d}\n")); }
    let src = format!("{}\n{}\nFinal decisions of the meeting:\n{}",
        render_section(parts, "key points", |d| d.key_points.clone()),
        render_section(parts, "open questions", |d| d.open_questions.clone()),
        if decided.is_empty() { "none\n".into() } else { decided.clone() });
    let shape_b = r#"{"keyPoints": ["…"], "openQuestions": ["…"]}"#;
    let system = format!("You are an expert executive assistant writing the final minutes of a long meeting from notes taken on its {n} consecutive parts.\n\n{rules}\n\n\
        Task: write the key points and the open questions of the whole meeting.\n\
        - keyPoints: 6–10 self-contained statements of the most important facts, needs, problems, risks and figures (keep the numbers with what they mean). Merge duplicates; later parts override earlier ones. Do not repeat the final decisions.\n\
        - openQuestions: every question that is still open at the end of the meeting: things to find out, confirm, decide or deliver information about later, unresolved risks. Merge duplicates. Drop a question only if a later part or a final decision answered it. Add who will find out if that was said. Short questions, usually 3–8.\n\n\
        Return only one JSON object in exactly this shape:\n{shape_b}");
    let schema_b = obj_schema(&[("keyPoints", arr.clone()), ("openQuestions", arr)]);
    let user = format!("{head}\n{src}\nWrite the key points and open questions as JSON in {name}.");
    let b = ask_obj(p, system, user, schema_b, shape_b, 2500, code, name, |v| {
        if !v.is_object() { return Err("the answer is not a JSON object".into()); }
        let k = list(v, &["keyPoints", "key_points"]);
        if k.is_empty() { return Err("\"keyPoints\" is empty".into()); }
        Ok(k.join(" "))
    }).await?;
    let key_points: Vec<String> = dedupe_similar(list(&b, &["keyPoints", "key_points"]))
        .into_iter().filter(|k| !decisions.iter().any(|d| similar(d, k))).collect();
    let mut open_questions = dedupe_similar(list(&b, &["openQuestions", "open_questions", "questions"]));
    if open_questions.is_empty() {
        // The model dropped them all: keep the last part's still-open questions rather than none.
        open_questions = dedupe_similar(parts.last().map(|x| x.2.open_questions.clone()).unwrap_or_default());
    }
    progress(NotesProgress::Writing { tokens: 2 });

    // 3. summary and title
    let mut src = String::new();
    for (i, (s0, e0, d)) in parts.iter().enumerate() {
        src.push_str(&format!("Part {} ({}–{}): {}\n", i + 1, fmt_time(*s0), fmt_time(*e0), d.summary));
    }
    let bullets = |t: &str, v: &[String]| if v.is_empty() { String::new() } else { format!("{t}:\n{}", v.iter().map(|x| format!("- {x}\n")).collect::<String>()) };
    src.push_str(&format!("\n{}{}{}{}", bullets("Final decisions", &decisions),
        bullets("Action items", &action_items.iter().map(|x| x.text.clone()).collect::<Vec<_>>()),
        bullets("Key points", &key_points), bullets("Open questions", &open_questions)));
    let shape_c = r#"{"summary": "…", "title": "…"}"#;
    let system = format!("You are an expert executive assistant writing the final minutes of a long meeting.\n\n{rules}\n\n\
        Task: write the summary and the title from the notes below.\n\
        - summary: 4–6 sentences of flowing prose in the past tense: who met and why, what was discussed, the main outcomes (scope, money, dates, agreements) and what happens next. No lists.\n\
        - title: specific, 3–8 words, names the subject (client, project or topic). No date, no words like \"Meeting notes\" or \"Minutes\".\n\n\
        Return only one JSON object in exactly this shape:\n{shape_c}");
    let schema_c = obj_schema(&[("summary", json!({"type": "string"})), ("title", json!({"type": "string"}))]);
    let user = format!("{head}\n{src}\nWrite the summary and title as JSON in {name}.");
    let c = ask_obj(p, system, user, schema_c, shape_c, 1200, code, name, |v| {
        let s = field(v, &["summary"]).map(as_text).unwrap_or_default();
        if s.is_empty() { return Err("\"summary\" is missing or empty".into()); }
        if field(v, &["title"]).map(as_text).unwrap_or_default().is_empty() { return Err("\"title\" is missing or empty".into()); }
        Ok(s)
    }).await?;
    Ok(Draft {
        title: field(&c, &["title"]).map(as_text).unwrap_or_default(),
        summary: field(&c, &["summary"]).map(as_text).unwrap_or_default(),
        key_points, decisions, action_items, open_questions, proposals: vec![],
    })
}

/// Generate notes. See [`generate_notes_with_progress`].
pub async fn generate_notes(transcript: &Transcript, opts: &NotesOptions) -> Result<Notes> {
    generate_notes_with_progress(transcript, opts, &mut |_p| {}).await
}

/// The core product: professional minutes in the meeting's language (or `opts.language`).
///
/// Short meetings go in one request. Longer ones are split by time into chunks that fit the
/// provider's context (24k chars local / 400k cloud, or `opts.max_chunk_chars`); each chunk is
/// condensed into partial notes (map), the partials are merged into the final notes (reduce),
/// hierarchically if they are still too long. Every answer is strict JSON (schema-constrained
/// where the provider supports it), validated, repaired once, then grounded: participants come
/// from the speaker names, owners/deadlines not found in the transcript are dropped.
pub async fn generate_notes_with_progress(transcript: &Transcript, opts: &NotesOptions,
    progress: &mut (dyn FnMut(NotesProgress) + Send)) -> Result<Notes> {
    let lines = transcript_lines(transcript);
    if lines.is_empty() { return Err(Error::Invalid("the transcript is empty".into())); }
    let (meeting_code, meeting_name) = lang::normalize(&transcript.language);
    let (code, name) = match opts.language.as_deref().filter(|l| !l.trim().is_empty()) {
        Some(l) => lang::normalize(l),
        None => (meeting_code.clone(), meeting_name.clone()),
    };
    let p = &opts.provider;
    let budget = opts.max_chunk_chars.unwrap_or_else(|| p.context_chars());
    let participants = participants_of(transcript, &opts.participants_hint);
    let head = header(opts, &participants, &meeting_name);
    let chunks = chunk_lines(&lines, budget);

    let (draft, source) = if chunks.len() == 1 {
        progress(NotesProgress::Writing { tokens: 0 });
        let src = format!("Transcript ([mm:ss] Name: text):\n{}", chunks[0].text);
        let user = format!("{head}\n{src}\n\nWrite the minutes as JSON in {name}.");
        (ask_draft(p, system_final(&name, &code), user, true, &code, &name, 3000, opts.thorough, progress, true).await?, src)
    } else {
        // map
        let total = chunks.len();
        let mut parts: Vec<(f64, f64, Draft)> = vec![];
        for (i, c) in chunks.iter().enumerate() {
            progress(NotesProgress::Part { index: i + 1, total });
            let user = format!("{head}\nThis is part {} of {total} ({}–{}).\nTranscript ([mm:ss] Name: text):\n{}\n\nWrite the notes for this part as JSON in {name}.",
                i + 1, fmt_time(c.start), fmt_time(c.end), c.text);
            let d = ask_draft(p, system_partial(&name, &code), user, false, &code, &name, 1800, false, progress, false).await?;
            parts.push((c.start, c.end, d));
        }
        // hierarchical reduce while the partials do not fit one request
        while render_partials(&parts).len() > budget && parts.len() > 2 {
            let group = (parts.len() / 2).clamp(2, 8);
            let mut next = vec![];
            for g in parts.chunks(group) {
                if g.len() == 1 { next.push(g[0].clone()); continue; }
                let user = format!("{head}\nNotes from consecutive parts of the meeting:\n\n{}\nCombine them into the notes for this whole stretch, as JSON in {name}. Curate, do not concatenate: merge near-duplicates; requirements and facts go to keyPoints, only real agreements to decisions; later parts override earlier ones; keep every distinct action item someone committed to.",
                    render_partials(g));
                let d = ask_draft(p, system_partial(&name, &code), user, false, &code, &name, 2200, false, progress, false).await?;
                next.push((g[0].0, g[g.len() - 1].1, d));
            }
            parts = next;
        }
        progress(NotesProgress::Writing { tokens: 0 });
        let d = consolidate(p, &head, &parts, &code, &name, progress).await?;
        (d, format!("Notes per part of the meeting, in order:\n\n{}", render_partials(&parts)))
    };
    let draft = if opts.review {
        progress(NotesProgress::Reviewing);
        review(p, &head, &source, draft, &code, &name).await
    } else { draft };
    Ok(finalize(draft, transcript, opts, &code))
}

// ---------------------------------------------------------------- translation

fn translation_schema(n_items: usize) -> Value {
    let list = json!({"type": "array", "items": {"type": "string"}});
    json!({"type": "object", "properties": {
        "title": {"type": "string"}, "summary": {"type": "string"}, "keyPoints": list, "decisions": list,
        "actionItems": {"type": "array", "items": {"type": "object", "properties": {"text": {"type": "string"}, "due": {"type": "string"}},
            "required": ["text", "due"], "additionalProperties": false}, "minItems": n_items, "maxItems": n_items},
        "openQuestions": list},
        "required": ["title", "summary", "keyPoints", "decisions", "actionItems", "openQuestions"], "additionalProperties": false})
}

fn check_translation(v: &Value, n: &Notes) -> std::result::Result<(), String> {
    let len = |k: &str| v.get(k).and_then(Value::as_array).map(|a| a.len());
    for (k, want) in [("keyPoints", n.key_points.len()), ("decisions", n.decisions.len()), ("actionItems", n.action_items.len()), ("openQuestions", n.open_questions.len())] {
        if len(k) != Some(want) { return Err(format!("\"{k}\" must have exactly {want} items, in the original order")); }
    }
    if v.get("summary").and_then(Value::as_str).map(str::trim).unwrap_or("").is_empty() { return Err("\"summary\" is empty".into()); }
    Ok(())
}

/// Translate notes into `target_language` ("en", "German", …), keeping structure, ids, owners,
/// done flags and participants. The result's `language` is the target code.
pub async fn translate_notes(notes: &Notes, target_language: &str, provider: &Provider) -> Result<Notes> {
    let (code, name) = lang::normalize(target_language);
    let (_, src_name) = lang::normalize(&notes.language);
    let input = json!({
        "title": notes.title, "summary": notes.summary, "keyPoints": notes.key_points, "decisions": notes.decisions,
        "actionItems": notes.action_items.iter().map(|a| json!({"text": a.text, "due": a.due.clone().unwrap_or_default()})).collect::<Vec<_>>(),
        "openQuestions": notes.open_questions,
    });
    let system = format!("You are a professional translator of business documents. Translate every text value of the JSON from {src_name} into {name}. {}\nKeep the JSON keys. Keep every list the same length and in the same order. Keep names of people, companies and products, numbers, amounts and currency symbols (€ stays €) unchanged. An empty \"due\" stays empty. Return only the translated JSON object.", style_hint(&code));
    let mut req = LlmRequest::new(system.clone(), vec![Msg::user(serde_json::to_string_pretty(&input).unwrap_or_default())]);
    req.json_schema = Some(translation_schema(notes.action_items.len()));
    req.max_tokens = 4000;
    req.num_ctx = Some(num_ctx_for(input.to_string().len() * 2, 4000));
    let raw = http::complete(provider, &req, &mut |_t: &str| {}).await?;
    let v = match extract_json(&raw).and_then(|v| check_translation(&v, notes).map(|_| v)) {
        Ok(v) => v,
        Err(problem) => {
            let mut fix = req.clone();
            fix.messages = vec![Msg::user(format!("{}\n\nYour previous answer had a problem: {problem}. Translate again.", serde_json::to_string_pretty(&input).unwrap_or_default()))];
            let raw2 = http::complete(provider, &fix, &mut |_t: &str| {}).await?;
            let v = extract_json(&raw2).map_err(Error::Parse)?;
            check_translation(&v, notes).map_err(|e| Error::Parse(format!("{e} (after one repair attempt)")))?;
            v
        }
    };
    let s = |k: &str| v[k].as_str().map(clean).unwrap_or_default();
    let l = |k: &str| v[k].as_array().map(|a| a.iter().map(as_text).collect::<Vec<_>>()).unwrap_or_default();
    let items = notes.action_items.iter().zip(v["actionItems"].as_array().cloned().unwrap_or_default()).map(|(a, t)| ActionItem {
        id: a.id.clone(), owner: a.owner.clone(), done: a.done,
        text: { let x = as_text(&t); if x.is_empty() { a.text.clone() } else { x } },
        due: a.due.as_ref().map(|d| t["due"].as_str().map(clean).filter(|x| !x.is_empty()).unwrap_or_else(|| d.clone())),
    }).collect();
    Ok(Notes {
        title: { let t = s("title"); if t.is_empty() { notes.title.clone() } else { t } },
        date: notes.date.clone(), participants: notes.participants.clone(),
        summary: s("summary"), key_points: l("keyPoints"), decisions: l("decisions"), action_items: items,
        open_questions: l("openQuestions"), language: code, model: provider.model.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use recap_core::Segment;

    fn seg(i: usize, spk: &str, start: f64, text: &str) -> Segment {
        Segment { id: format!("s{i}"), speaker: spk.into(), start, end: start + 4.0, text: text.into(), words: None, language: None }
    }

    fn tr() -> Transcript {
        let mut t = Transcript { language: "sk".into(), duration_sec: 600.0, segments: vec![], speakers: Default::default() };
        t.speakers.insert("S1".into(), "Marek".into());
        t.speakers.insert("S2".into(), "Tomáš".into());
        t.segments = vec![
            seg(1, "S1", 0.0, "Dobrý deň, začneme."),
            seg(2, "S1", 4.5, "Zmluvu pošlem do pondelka."),
            seg(3, "S2", 10.0, "Ja pripravím špecifikáciu do piatku a opýtam sa Jany z účtovníctva."),
            seg(4, "S3", 20.0, "Spustenie bude 31. januára."),
        ];
        t
    }

    #[test]
    fn lines_merge_same_speaker() {
        let l = transcript_lines(&tr());
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].text, "Dobrý deň, začneme. Zmluvu pošlem do pondelka.");
        assert_eq!(l[2].speaker, "S3");
        assert_eq!(render_line(&l[1]), "[00:10] Tomáš: Ja pripravím špecifikáciu do piatku a opýtam sa Jany z účtovníctva.");
        assert_eq!(fmt_time(3725.0), "1:02:05");
    }

    #[test]
    fn chunking_by_time_with_overlap_and_long_lines() {
        let lines: Vec<Line> = (0..100).map(|i| Line { start: i as f64 * 30.0, end: i as f64 * 30.0 + 25.0,
            speaker: if i % 2 == 0 { "Marek".into() } else { "Tomáš".into() }, text: format!("Veta číslo {i} o projekte a termínoch.") }).collect();
        let total: usize = lines.iter().map(|l| render_line(l).len() + 1).sum();
        let chunks = chunk_lines(&lines, 1000);
        assert!(chunks.len() >= total / 1000);
        for c in &chunks { assert!(c.text.len() <= 1000, "chunk too long: {}", c.text.len()); }
        for w in chunks.windows(2) {
            assert!(w[1].start <= w[0].end && w[1].start >= w[0].start, "time order / overlap");
            let last_of_prev = w[0].text.lines().last().unwrap();
            assert_eq!(w[1].text.lines().next().unwrap(), last_of_prev, "one-line overlap");
        }
        assert!(chunks.last().unwrap().text.contains("Veta číslo 99"));
        // every line appears somewhere
        for i in 0..100 { assert!(chunks.iter().any(|c| c.text.contains(&format!("Veta číslo {i} "))), "lost line {i}"); }
        // a single monster line is split at words
        let big = vec![Line { start: 0.0, end: 600.0, speaker: "Marek".into(), text: "slovo ".repeat(2000) }];
        let c = chunk_lines(&big, 1500);
        assert!(c.len() >= 8 && c.iter().all(|c| c.text.len() <= 1500));
        assert!(chunk_lines(&[], 1000).is_empty());
    }

    #[test]
    fn parses_clean_json() {
        let raw = r#"{"title":"Rezervačný systém","summary":"Stretnutie sa konalo.","keyPoints":["A"],"decisions":[],"actionItems":[{"text":"Poslať zmluvu","owner":"Marek","due":"do pondelka"}],"openQuestions":[]}"#;
        let d = parse_draft(raw, true).unwrap();
        assert_eq!(d.title, "Rezervačný systém");
        assert_eq!(d.action_items[0], DraftItem { text: "Poslať zmluvu".into(), owner: "Marek".into(), due: "do pondelka".into() });
    }

    #[test]
    fn parses_messy_answers() {
        let raw = "<think>hmm</think>Sure! Here are the notes:\n```json\n{\n \"title\": \"X\",\n \"summary\": [\"Prvá veta.\", \"Druhá veta.\"],\n \"key_points\": \"- bod jeden\\n- bod dva\",\n \"decisions\": [\"- Cena je 7 900 €\",],\n \"action_items\": [\"Poslať zmluvu\", {\"task\": \"Pripraviť špecifikáciu\", \"assignee\": \"Tomáš\", \"deadline\": \"do piatku\"}],\n \"open_questions\": [{\"text\": \"Money S3?\"}],\n}\n```\nHope this helps.";
        let d = parse_draft(raw, true).unwrap();
        assert_eq!(d.summary, "Prvá veta. Druhá veta.");
        assert_eq!(d.key_points, vec!["bod jeden", "bod dva"]);
        assert_eq!(d.decisions, vec!["Cena je 7 900 €"]);
        assert_eq!(d.action_items.len(), 2);
        assert_eq!(d.action_items[1].owner, "Tomáš");
        assert_eq!(d.action_items[1].due, "do piatku");
        assert_eq!(d.open_questions, vec!["Money S3?"]);
    }

    #[test]
    fn rejects_unusable_answers() {
        assert!(parse_draft("I cannot do that.", true).unwrap_err().contains("no JSON"));
        assert!(parse_draft(r#"{"title":"T","summary":"S","keyPoints":["a""#, true).is_err()); // cut off
        assert!(parse_draft(r#"{"title":"T","summary":""}"#, true).unwrap_err().contains("summary"));
        assert!(parse_draft(r#"{"summary":"S"}"#, true).unwrap_err().contains("title"));
        assert!(parse_draft(r#"{"summary":"S"}"#, false).is_ok());
        assert!(parse_draft(r#"["a"]"#, false).is_err());
    }

    #[test]
    fn strips_trailing_commas_only_outside_strings() {
        assert_eq!(strip_trailing_commas(r#"{"a":"x,}","b":[1,2,],}"#), r#"{"a":"x,}","b":[1,2]}"#);
    }

    #[test]
    fn grounding_owner_and_due() {
        let t = tr();
        let tw: Vec<String> = t.segments.iter().flat_map(|s| words(&s.text)).collect();
        let parts = vec!["Marek".to_string(), "Tomáš".to_string(), "Martina Kováčová".to_string(), "Speaker 3".to_string()];
        assert_eq!(ground_owner("Tomáš", &parts, &tw).as_deref(), Some("Tomáš"));
        assert_eq!(ground_owner("Tomášovi", &parts, &tw).as_deref(), Some("Tomáš"));
        assert_eq!(ground_owner("Kováčová", &parts, &tw).as_deref(), Some("Martina Kováčová"));
        assert_eq!(ground_owner("speaker 3", &parts, &tw).as_deref(), Some("Speaker 3"));
        assert_eq!(ground_owner("Jana", &parts, &tw).as_deref(), Some("Jana"), "named in the transcript");
        assert_eq!(ground_owner("Peter Novák", &parts, &tw), None, "invented");
        assert_eq!(ground_owner("", &parts, &tw), None);
        assert_eq!(ground_owner("Neuvedené", &parts, &tw), None);
        assert_eq!(ground_due("do piatku", &tw).as_deref(), Some("do piatku"));
        assert_eq!(ground_due("piatok", &tw).as_deref(), Some("piatok"));
        assert_eq!(ground_due("31. januára", &tw).as_deref(), Some("31. januára"));
        assert_eq!(ground_due("31", &tw).as_deref(), Some("31"));
        assert_eq!(ground_due("2026-12-15", &tw), None);
        assert_eq!(ground_due("Okamžite", &tw), None);
        assert_eq!(ground_due("", &tw), None);
    }

    #[test]
    fn finalize_is_deterministic_and_grounded() {
        let t = tr();
        let mut o = NotesOptions::new(Provider::ollama("qwen3.5:9b"));
        o.meeting_date = Some("2026-11-26".into());
        o.participants_hint = vec!["marek".into(), "Martina Kováčová".into()];
        let d = Draft { title: "T".into(), summary: "S.".into(), key_points: vec!["A".into(), "a".into()], decisions: vec![],
            action_items: vec![
                DraftItem { text: "Poslať zmluvu".into(), owner: "Marek".into(), due: "do pondelka".into() },
                DraftItem { text: "Poslať  zmluvu".into(), owner: "Marek".into(), due: "".into() },
                DraftItem { text: "Zavolať".into(), owner: "Všetci".into(), due: "Trvalo".into() },
            ], open_questions: vec![], proposals: vec![] };
        let n = finalize(d, &t, &o, "sk");
        assert_eq!(n.participants, vec!["Marek", "Tomáš", "S3", "Martina Kováčová"]);
        assert_eq!(n.date, "2026-11-26");
        assert_eq!(n.key_points, vec!["A"]);
        assert_eq!(n.action_items.len(), 2);
        assert_eq!(n.action_items[0].id, "a1");
        assert_eq!(n.action_items[0].due.as_deref(), Some("do pondelka"));
        assert_eq!(n.action_items[1].id, "a2");
        assert_eq!(n.action_items[1].owner, None);
        assert_eq!(n.action_items[1].due, None);
        assert_eq!(n.model, "qwen3.5:9b");
        assert_eq!(n.language, "sk");
    }

    #[test]
    fn schema_shapes() {
        let s = notes_schema(true);
        assert_eq!(s["required"].as_array().unwrap().len(), 6);
        assert_eq!(s["additionalProperties"], false);
        assert!(notes_schema(false)["properties"].get("title").is_none());
        let ps = notes_schema(false);
        let partial: Vec<&str> = ps["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(partial, ["actionItems", "decisions", "proposals", "keyPoints", "openQuestions", "summary"]);
        let keys: Vec<&String> = s["properties"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["actionItems", "decisions", "keyPoints", "openQuestions", "summary", "title"], "details before summary/title");
        let item: Vec<&String> = s["properties"]["actionItems"]["items"]["properties"].as_object().unwrap().keys().collect();
        assert_eq!(item, ["text", "owner", "due"], "text before owner/due (needs preserve_order)");
        assert_eq!(num_ctx_for(24_000, 3000), 14336);
        assert_eq!(num_ctx_for(100, 500), 8192);
        assert_eq!(num_ctx_for(1_000_000, 3000), 32768);
    }

    #[test]
    fn near_duplicates() {
        assert!(similar("Záloha 2 000 € sa zaplatí vopred.", "Vopred sa zaplatí záloha 2 000 €"));
        assert!(!similar("Záloha 2 000 € sa zaplatí vopred.", "Faktúru vystaví účtovníčka."));
        let v = dedupe_similar(vec!["Poslať klientovi zmluvu".into(), "Faktúra do piatku".into(), "Poslať podpísanú zmluvu klientovi".into()]);
        assert_eq!(v, vec!["Poslať podpísanú zmluvu klientovi", "Faktúra do piatku"]);
        let d = parse_draft(r#"{"summary":"S","proposals":["Cena 5 000 €"],"decisions":[]}"#, false).unwrap();
        assert_eq!(d.proposals, vec!["Cena 5 000 €"]);
    }

    #[test]
    fn translation_check() {
        let n = Notes { summary: "S".into(), key_points: vec!["a".into()], ..Default::default() };
        assert!(check_translation(&json!({"summary": "S", "keyPoints": ["x"], "decisions": [], "actionItems": [], "openQuestions": []}), &n).is_ok());
        assert!(check_translation(&json!({"summary": "S", "keyPoints": [], "decisions": [], "actionItems": [], "openQuestions": []}), &n).is_err());
    }
}
