//! Notes → Markdown (export, `notes.md`, MCP `get_notes`). Headings follow `notes.language`.
use crate::lang;
use recap_core::Notes;

pub fn notes_to_markdown(n: &Notes) -> String {
    let h = lang::headings(&lang::normalize(&n.language).0);
    let mut s = String::new();
    s.push_str(&format!("# {}\n\n", if n.title.trim().is_empty() { "Meeting" } else { n.title.trim() }));
    let mut meta = vec![];
    if !n.date.is_empty() { meta.push(n.date.clone()); }
    if !n.participants.is_empty() { meta.push(format!("{}: {}", h[0], n.participants.join(", "))); }
    if !meta.is_empty() { s.push_str(&format!("{}\n\n", meta.join(" · "))); }
    if !n.summary.trim().is_empty() { s.push_str(&format!("## {}\n\n{}\n\n", h[1], n.summary.trim())); }
    let list = |s: &mut String, title: &str, items: &[String]| {
        if items.is_empty() { return; }
        s.push_str(&format!("## {title}\n\n"));
        for i in items { s.push_str(&format!("- {}\n", i.trim())); }
        s.push('\n');
    };
    list(&mut s, h[2], &n.key_points);
    list(&mut s, h[3], &n.decisions);
    if !n.action_items.is_empty() {
        s.push_str(&format!("## {}\n\n", h[4]));
        for a in &n.action_items {
            let mut extra = vec![];
            if let Some(o) = a.owner.as_deref().filter(|o| !o.is_empty()) { extra.push(format!("{}: {o}", h[6])); }
            if let Some(d) = a.due.as_deref().filter(|d| !d.is_empty()) { extra.push(format!("{}: {d}", h[7])); }
            let tail = if extra.is_empty() { String::new() } else { format!(" — {}", extra.join(", ")) };
            s.push_str(&format!("- [{}] {}{}\n", if a.done { "x" } else { " " }, a.text.trim(), tail));
        }
        s.push('\n');
    }
    list(&mut s, h[5], &n.open_questions);
    s.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use recap_core::ActionItem;
    #[test]
    fn renders_slovak() {
        let n = Notes { title: "Rezervačný systém".into(), date: "2026-11-26".into(), participants: vec!["Marek".into(), "Tomáš".into()],
            summary: "Zhrnutie.".into(), key_points: vec!["Bod".into()], decisions: vec![],
            action_items: vec![ActionItem { id: "a1".into(), text: "Poslať zmluvu".into(), owner: Some("Marek".into()), due: Some("do pondelka".into()), done: false }],
            open_questions: vec!["Money S3?".into()], language: "sk".into(), model: "m".into() };
        let md = notes_to_markdown(&n);
        assert!(md.starts_with("# Rezervačný systém\n\n2026-11-26 · Účastníci: Marek, Tomáš"));
        assert!(md.contains("## Úlohy\n\n- [ ] Poslať zmluvu — Zodpovedá: Marek, Termín: do pondelka"));
        assert!(!md.contains("## Rozhodnutia"));
        assert!(md.contains("## Otvorené otázky"));
    }
}
