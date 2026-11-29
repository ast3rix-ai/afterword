//! Live tests against the local Ollama. Ignored by default; run one at a time:
//!   cargo test --test integration -- --ignored --nocapture notes_sk
//! Model: RECAP_TEST_MODEL, else the best installed one (pick_local_model).
//! Outputs: <repo>/tests/out/<name>.{json,md} plus timings in <name>.txt.
use recap_ai::*;
use std::path::PathBuf;
use std::time::Instant;

fn repo() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..") }

fn fixture(name: &str) -> Transcript {
    let p = repo().join("tests/fixtures").join(name);
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

async fn provider() -> Provider {
    if let Ok(m) = std::env::var("RECAP_TEST_MODEL") { return Provider::ollama(m); }
    let installed = list_local_models().await.expect("Ollama is not running");
    Provider::ollama(pick_local_model(&installed).expect("no suitable local model installed"))
}

fn save(name: &str, notes: &Notes, log: &str) {
    let out = repo().join("tests/out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join(format!("{name}.json")), serde_json::to_string_pretty(notes).unwrap()).unwrap();
    std::fs::write(out.join(format!("{name}.md")), notes_to_markdown(notes)).unwrap();
    std::fs::write(out.join(format!("{name}.txt")), log).unwrap();
    println!("{log}\n{}", notes_to_markdown(notes));
}

async fn run(name: &str, fixture_name: &str, date: &str, chunk: Option<usize>) -> Notes {
    let t = fixture(fixture_name);
    let p = provider().await;
    let mut o = NotesOptions::new(p.clone());
    o.meeting_date = Some(date.into());
    o.max_chunk_chars = chunk;
    o.thorough = std::env::var("RECAP_TEST_THOROUGH").is_ok_and(|v| v == "1");
    let started = Instant::now();
    let mut events = vec![];
    let n = generate_notes_with_progress(&t, &o, &mut |e| {
        if !matches!(e, NotesProgress::Writing { tokens } if tokens > 0) { events.push(format!("{:>6.1}s {e:?}", started.elapsed().as_secs_f64())); }
    }).await;
    let secs = started.elapsed().as_secs_f64();
    let _ = http::unload(&p).await;
    let n = n.unwrap_or_else(|e| panic!("{name}: {e}"));
    let log = format!("{name}: model {} · {:.0} s audio · {} chars · {secs:.1} s\n{}", p.model, t.duration_sec,
        t.segments.iter().map(|s| s.text.len()).sum::<usize>(), events.join("\n"));
    save(name, &n, &log);
    assert!(!n.title.is_empty() && !n.summary.is_empty());
    assert!(!n.action_items.is_empty());
    n
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn notes_sk() {
    let n = run("notes-sk", "notes-sk.json", "2026-11-26", None).await;
    assert_eq!(n.language, "sk");
    assert_eq!(n.participants, vec!["Marek", "Martina Kováčová", "Tomáš"], "order of first appearance");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn notes_en() {
    let n = run("notes-en", "notes-en.json", "2026-11-27", None).await;
    assert_eq!(n.language, "en");
    assert_eq!(n.participants, vec!["Marek", "Speaker 3", "Tomáš"], "order of first appearance");
}

/// Forces map-reduce on the Slovak fixture (~4.9k chars → 3 parts at 2.6k) to exercise the long-meeting path.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn notes_sk_mapreduce() {
    run("notes-sk-mapreduce", "notes-sk.json", "2026-11-26", Some(2600)).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn translate_and_chat_sk() {
    let p = provider().await;
    let path = repo().join("tests/out/notes-sk.json");
    let notes: Notes = serde_json::from_str(&std::fs::read_to_string(&path).expect("run notes_sk first")).unwrap();
    let t0 = Instant::now();
    let en = translate_notes(&notes, "English", &p).await.unwrap();
    let tr_secs = t0.elapsed().as_secs_f64();
    let m = Meeting { id: "fixture-sk".into(), created_at: "2026-11-26T10:00:00Z".into(),
        source: recap_core::Source { kind: recap_core::SourceKind::File, path: None }, audio_path: String::new(),
        transcript: Some(fixture("notes-sk.json")), notes: Some(notes.clone()), chat: vec![], status: recap_core::Status::Ready, error: None };
    let t1 = Instant::now();
    let mut streamed = String::new();
    let answer = chat_stream(&m, &[], "Draft a short follow-up email to the client in English summarising what we agreed and the next steps.", &p,
        &mut |t: &str| streamed.push_str(t)).await.unwrap();
    let chat_secs = t1.elapsed().as_secs_f64();
    let t2 = Instant::now();
    let answer_sk = chat_stream(&m, &[], "Koľko bude stáť prvá fáza a kedy sa platí?", &p, &mut |_t: &str| {}).await.unwrap();
    let chat2_secs = t2.elapsed().as_secs_f64();
    let _ = http::unload(&p).await;
    assert_eq!(streamed, answer);
    assert_eq!(en.action_items.len(), notes.action_items.len());
    let log = format!("translate sk→en {tr_secs:.1} s · chat (en email) {chat_secs:.1} s · chat (sk question) {chat2_secs:.1} s\n\n--- email ---\n{answer}\n\n--- sk answer ---\n{answer_sk}\n");
    save("notes-sk-translated-en", &en, &log);
}
