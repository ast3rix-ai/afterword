//! Runs a sidecar process with line callbacks for stdout/stderr and cooperative cancellation
//! (the child is killed within ~50 ms of `cancel` turning true).

use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    /// last ~40 stderr lines
    pub stderr_tail: String,
}

/// Lines are split on '\n' and '\r' (progress bars use carriage returns). Invalid UTF-8 is replaced.
fn for_each_line(r: impl std::io::Read, f: &(dyn Fn(&str) + Sync)) {
    let mut r = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                for part in buf.split(|b| *b == b'\r' || *b == b'\n') {
                    if !part.is_empty() {
                        f(&String::from_utf8_lossy(part));
                    }
                }
            }
        }
    }
}

pub fn run(
    mut cmd: Command,
    on_stdout: &(dyn Fn(&str) + Sync),
    on_stderr: &(dyn Fn(&str) + Sync),
    cancel: &AtomicBool,
) -> Result<Output> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let program = format!("{:?}", cmd.get_program());
    let mut child = cmd.spawn().with_context(|| format!("could not start {program}"))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let tail = std::sync::Mutex::new(std::collections::VecDeque::<String>::new());
    let mut killed = false;
    let status = std::thread::scope(|s| {
        s.spawn(|| for_each_line(stdout, on_stdout));
        s.spawn(|| {
            for_each_line(stderr, &|l: &str| {
                on_stderr(l);
                let mut t = tail.lock().unwrap();
                t.push_back(l.to_string());
                if t.len() > 40 {
                    t.pop_front();
                }
            })
        });
        loop {
            if let Some(st) = child.try_wait()? {
                return Ok::<_, anyhow::Error>(st);
            }
            if cancel.load(Ordering::SeqCst) && !killed {
                let _ = child.kill();
                killed = true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    })?;
    if killed || cancel.load(Ordering::SeqCst) {
        bail!(crate::CANCELLED);
    }
    let stderr_tail = tail.into_inner().unwrap().into_iter().collect::<Vec<_>>().join("\n");
    Ok(Output { success: status.success(), code: status.code(), stderr_tail })
}
