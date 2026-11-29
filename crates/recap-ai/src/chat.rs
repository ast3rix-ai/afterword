//! "Ask about this meeting": grounded, streaming chat.
use crate::http::{self, LlmRequest, Msg, Role};
use crate::notes::{chunk_lines, fmt_time, render_line, speaker_name, transcript_lines};
use crate::provider::Provider;
use crate::{markdown, Error, Result};
use recap_core::{ChatMessage, Meeting};

const SYSTEM: &str = "You are Afterword, an assistant that helps the user work with one meeting: answer questions about it and get follow-up work done.

- Answer in the language of the user's latest message, unless they ask for another language.
- Base every statement about the meeting on the transcript and notes below. If the meeting does not contain the answer, say so plainly; never guess names, numbers, dates or commitments.
- When you quote or rely on a specific moment, cite its time like [12:34].
- You can draft follow-up emails, task lists, summaries for someone who missed the meeting and translations. Drafts promise only what was agreed in the meeting; mark anything the user must fill in as [brackets].
- Refer to people by the names used in the meeting. Be concise; use Markdown lists where they help.";

/// Words used to pick relevant transcript passages for long meetings.
fn keywords(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(|w| w.to_lowercase().chars().take(5).collect()).collect()
}

/// Meeting context for the system prompt: notes + transcript (or the most relevant excerpts of it
/// when it does not fit `budget` characters).
pub fn meeting_context(meeting: &Meeting, query: &str, budget: usize) -> String {
    let mut s = String::new();
    if let Some(n) = &meeting.notes {
        s.push_str("## Notes\n\n");
        s.push_str(&markdown::notes_to_markdown(n));
        s.push('\n');
    }
    let Some(t) = &meeting.transcript else {
        s.push_str("(No transcript is available for this meeting yet.)\n");
        return s;
    };
    let mut names: Vec<String> = t.speakers.keys().map(|k| speaker_name(t, k)).collect();
    names.dedup();
    let lines = transcript_lines(t);
    let full: Vec<String> = lines.iter().map(render_line).collect();
    let full_len: usize = full.iter().map(|l| l.len() + 1).sum();
    let room = budget.saturating_sub(s.len()).max(2000);
    s.push_str(&format!("## Transcript\n\nLanguage: {} · Duration: {} · Speakers: {}\n\n", t.language, fmt_time(t.duration_sec), names.join(", ")));
    if full_len <= room {
        s.push_str(&full.join("\n"));
        return s;
    }
    // Long meeting: score ~3k-char windows by keyword overlap with the question, keep the best
    // ones that fit, in time order.
    let chunks = chunk_lines(&lines, 3000);
    let q = keywords(query);
    let mut scored: Vec<(usize, usize)> = chunks.iter().enumerate().map(|(i, c)| {
        let low = c.text.to_lowercase();
        (q.iter().filter(|k| low.contains(k.as_str())).count(), i)
    }).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut keep = vec![];
    let mut used = 0;
    for (_, i) in scored {
        if used + chunks[i].text.len() > room { continue; }
        used += chunks[i].text.len() + 8;
        keep.push(i);
    }
    keep.sort();
    s.push_str("(Long meeting: only the passages most relevant to the question are shown.)\n\n");
    let parts: Vec<&str> = keep.iter().map(|&i| chunks[i].text.as_str()).collect();
    s.push_str(&parts.join("\n[…]\n"));
    s
}

/// Turn stored chat history into alternating user/assistant messages (last 12), starting with user.
fn history_msgs(history: &[ChatMessage]) -> Vec<Msg> {
    let mut out: Vec<Msg> = vec![];
    for m in history.iter().rev().take(12).rev() {
        let role = match m.role.as_str() { "user" => Role::User, "assistant" => Role::Assistant, _ => continue };
        if m.content.trim().is_empty() { continue; }
        if out.is_empty() && role == Role::Assistant { continue; }
        match out.last_mut() {
            Some(last) if last.role == role => { last.content.push_str("\n\n"); last.content.push_str(&m.content); }
            _ => out.push(Msg { role, content: m.content.clone() }),
        }
    }
    out
}

/// Build the request (pure; exposed for tests and for apps that want to inspect it).
pub fn build_chat_request(meeting: &Meeting, history: &[ChatMessage], question: &str, provider: &Provider) -> Result<LlmRequest> {
    let q = question.trim();
    if q.is_empty() { return Err(Error::Invalid("empty question".into())); }
    let budget = provider.context_chars();
    let last_user = history.iter().rev().find(|m| m.role == "user").map(|m| m.content.as_str()).unwrap_or("");
    let ctx = meeting_context(meeting, &format!("{q} {last_user}"), budget.saturating_sub(4000));
    let system = format!("{SYSTEM}\n\nMeeting id: {} · recorded {}\n\n{ctx}", meeting.id, meeting.created_at);
    let mut messages = history_msgs(history);
    if messages.last().is_some_and(|m| m.role == Role::User) {
        messages.push(Msg::assistant("(no answer)"));
    }
    messages.push(Msg::user(q));
    let mut req = LlmRequest::new(system, messages);
    req.temperature = Some(0.4);
    req.max_tokens = 4000;
    let chars = req.system.len() + req.messages.iter().map(|m| m.content.len()).sum::<usize>();
    req.num_ctx = Some(((chars / 3) as u32 + 5000).div_ceil(2048).clamp(4, 16) * 2048);
    Ok(req)
}

/// Stream an answer about `meeting`. `on_token` receives text as it arrives; the full answer is
/// returned. The caller appends both messages to `meeting.chat` and saves the meeting.
pub async fn chat_stream(meeting: &Meeting, history: &[ChatMessage], question: &str, provider: &Provider,
    on_token: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    let req = build_chat_request(meeting, history, question, provider)?;
    http::complete(provider, &req, on_token).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use recap_core::{Notes, Segment, Source, SourceKind, Status, Transcript};

    fn meeting(n_segments: usize) -> Meeting {
        let mut t = Transcript { language: "sk".into(), duration_sec: 60.0 * n_segments as f64, segments: vec![], speakers: Default::default() };
        t.speakers.insert("S1".into(), "Marek".into());
        for i in 0..n_segments {
            let text = if i == n_segments / 2 { "Cena bude sedemtisíc deväťsto eur.".to_string() } else { format!("Rozprávame sa o téme číslo {i} a ničom podstatnom.") };
            t.segments.push(Segment { id: format!("s{i}"), speaker: "S1".into(), start: i as f64 * 60.0, end: i as f64 * 60.0 + 5.0, text, words: None, language: None });
        }
        Meeting { id: "m1".into(), created_at: "2026-11-26T10:00:00Z".into(), source: Source { kind: SourceKind::File, path: None },
            audio_path: "a.m4a".into(), transcript: Some(t), notes: Some(Notes { title: "Rezervácie".into(), summary: "Zhrnutie.".into(), language: "sk".into(), ..Default::default() }),
            chat: vec![], status: Status::Ready, error: None }
    }

    fn cm(role: &str, c: &str) -> ChatMessage { ChatMessage { role: role.into(), content: c.into(), at: "t".into() } }

    #[test]
    fn full_transcript_when_it_fits() {
        let r = build_chat_request(&meeting(10), &[], "Aká je cena?", &Provider::ollama("m")).unwrap();
        assert!(r.system.contains("# Rezervácie"));
        assert!(r.system.contains("[05:00] Marek: Cena bude sedemtisíc deväťsto eur."));
        assert!(!r.system.contains("Long meeting"));
        assert_eq!(r.messages.len(), 1);
    }

    #[test]
    fn retrieval_for_long_meetings() {
        let m = meeting(2000);
        let ctx = meeting_context(&m, "Aká bola cena?", 8000);
        assert!(ctx.contains("Long meeting"));
        assert!(ctx.contains("Cena bude sedemtisíc"), "relevant passage kept");
        assert!(ctx.len() < 12_000);
    }

    #[test]
    fn history_alternates_and_starts_with_user() {
        let h = vec![cm("assistant", "hello"), cm("user", "a"), cm("user", "b"), cm("assistant", "c"), cm("system", "x")];
        let r = build_chat_request(&meeting(3), &h, "d", &Provider::anthropic("claude-sonnet-5-5")).unwrap();
        let roles: Vec<Role> = r.messages.iter().map(|m| m.role).collect();
        assert_eq!(roles, vec![Role::User, Role::Assistant, Role::User]);
        assert_eq!(r.messages[0].content, "a\n\nb");
        assert!(build_chat_request(&meeting(3), &[], "  ", &Provider::ollama("m")).is_err());
    }
}
