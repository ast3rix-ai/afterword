//! Language codes, names for prompts, localized section headings and a cheap
//! "is this text in the expected language" check used to catch small models drifting to English.

/// (code, English name, native name)
const LANGS: &[(&str, &str, &str)] = &[
    ("sk", "Slovak", "slovenčina"), ("cs", "Czech", "čeština"), ("en", "English", "English"),
    ("de", "German", "Deutsch"), ("es", "Spanish", "español"), ("fr", "French", "français"),
    ("pl", "Polish", "polski"), ("hu", "Hungarian", "magyar"), ("uk", "Ukrainian", "українська"),
    ("it", "Italian", "italiano"), ("pt", "Portuguese", "português"), ("ja", "Japanese", "日本語"),
    ("zh", "Chinese", "中文"), ("ru", "Russian", "русский"), ("nl", "Dutch", "Nederlands"),
    ("sl", "Slovenian", "slovenščina"), ("hr", "Croatian", "hrvatski"), ("sr", "Serbian", "српски"),
    ("ro", "Romanian", "română"), ("bg", "Bulgarian", "български"), ("sv", "Swedish", "svenska"),
    ("da", "Danish", "dansk"), ("no", "Norwegian", "norsk"), ("fi", "Finnish", "suomi"),
    ("tr", "Turkish", "Türkçe"), ("el", "Greek", "Ελληνικά"), ("ko", "Korean", "한국어"),
    ("ar", "Arabic", "العربية"), ("he", "Hebrew", "עברית"), ("hi", "Hindi", "हिन्दी"),
];

/// Normalize "sk", "sk-SK", "Slovak", "slovenčina" → ("sk", "Slovak"). Unknown input is kept
/// as given (code = lowercased input, name = input) so any whisper language still works.
pub fn normalize(input: &str) -> (String, String) {
    let s = input.trim();
    let low = s.to_lowercase();
    let base = low.split(['-', '_']).next().unwrap_or(&low);
    for (code, en, native) in LANGS {
        if base == *code || low == en.to_lowercase() || low == native.to_lowercase() {
            return (code.to_string(), en.to_string());
        }
    }
    if s.is_empty() { return ("en".into(), "English".into()); }
    (low.clone(), s.to_string())
}

/// Section headings for rendered notes: [participants, summary, key points, decisions,
/// action items, open questions, owner, due].
pub fn headings(code: &str) -> [&'static str; 8] {
    match code {
        "sk" => ["Účastníci", "Zhrnutie", "Kľúčové body", "Rozhodnutia", "Úlohy", "Otvorené otázky", "Zodpovedá", "Termín"],
        "cs" => ["Účastníci", "Shrnutí", "Klíčové body", "Rozhodnutí", "Úkoly", "Otevřené otázky", "Odpovídá", "Termín"],
        "de" => ["Teilnehmende", "Zusammenfassung", "Wichtige Punkte", "Entscheidungen", "Aufgaben", "Offene Fragen", "Verantwortlich", "Fällig"],
        "pl" => ["Uczestnicy", "Podsumowanie", "Kluczowe punkty", "Decyzje", "Zadania", "Otwarte pytania", "Odpowiada", "Termin"],
        "hu" => ["Résztvevők", "Összefoglaló", "Fő pontok", "Döntések", "Feladatok", "Nyitott kérdések", "Felelős", "Határidő"],
        "es" => ["Participantes", "Resumen", "Puntos clave", "Decisiones", "Tareas", "Preguntas abiertas", "Responsable", "Fecha"],
        "fr" => ["Participants", "Résumé", "Points clés", "Décisions", "Actions", "Questions ouvertes", "Responsable", "Échéance"],
        "it" => ["Partecipanti", "Sintesi", "Punti chiave", "Decisioni", "Azioni", "Domande aperte", "Responsabile", "Scadenza"],
        "pt" => ["Participantes", "Resumo", "Pontos-chave", "Decisões", "Tarefas", "Questões em aberto", "Responsável", "Prazo"],
        "uk" => ["Учасники", "Підсумок", "Ключові моменти", "Рішення", "Завдання", "Відкриті питання", "Відповідальний", "Термін"],
        "nl" => ["Deelnemers", "Samenvatting", "Belangrijkste punten", "Besluiten", "Actiepunten", "Open vragen", "Eigenaar", "Deadline"],
        _ => ["Participants", "Summary", "Key points", "Decisions", "Action items", "Open questions", "Owner", "Due"],
    }
}

/// Letters that (almost) only appear in the given language family; used to detect drift.
fn marker_chars(code: &str) -> Option<&'static str> {
    Some(match code {
        "sk" => "áäčďéíĺľňóôŕšťúýž",
        "cs" => "áčďéěíňóřšťúůýž",
        "pl" => "ąćęłńóśźż",
        "hu" => "áéíóöőúüű",
        "de" => "äöüß",
        _ => return None,
    })
}

/// `false` when `text` is clearly not in `code` (e.g. Slovak notes written in English).
/// Conservative: only judges languages with distinctive letters, and English by the absence of them.
pub fn looks_like(text: &str, code: &str) -> bool {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 80 { return true; }
    let lower: String = letters.iter().flat_map(|c| c.to_lowercase()).collect();
    if let Some(marks) = marker_chars(code) {
        let hits = lower.chars().filter(|c| marks.contains(*c)).count();
        // Slovak/Czech prose has ~4–8 % marked letters; English has ~0.
        return hits as f64 / letters.len() as f64 > 0.01;
    }
    if code == "en" {
        let non_ascii = lower.chars().filter(|c| !c.is_ascii()).count();
        return (non_ascii as f64 / letters.len() as f64) < 0.02;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes() {
        assert_eq!(normalize("sk"), ("sk".into(), "Slovak".into()));
        assert_eq!(normalize("sk-SK"), ("sk".into(), "Slovak".into()));
        assert_eq!(normalize("Slovak"), ("sk".into(), "Slovak".into()));
        assert_eq!(normalize("slovenčina"), ("sk".into(), "Slovak".into()));
        assert_eq!(normalize("English").0, "en");
        assert_eq!(normalize("Klingon"), ("klingon".into(), "Klingon".into()));
    }
    #[test]
    fn detects_drift() {
        let sk = "Stretnutie sa zameriavalo na rozsah prvej fázy, termín spustenia a cenu. Klientka súhlasila s presunom platieb do druhej fázy.";
        let en = "The meeting focused on the scope of the first phase, the launch date and the price. The client agreed to move payments to phase two.";
        assert!(looks_like(sk, "sk"));
        assert!(!looks_like(en, "sk"));
        assert!(looks_like(en, "en"));
        assert!(!looks_like(sk, "en"));
        assert!(looks_like("short", "sk"));
    }
}
