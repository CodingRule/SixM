//! A started runtime: its process, what it prints, and how it ended.
//!
//! The runtime is a separate program. Its output is copied to a log file of
//! the launcher's own and, line by line, to the console; nothing is sent to it.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::LaunchPlan;
use crate::session::{Event, Level, Sink};

/// Lines shown in the console per second. A runtime can print far more than a
/// person reads; the rest is only in the log file.
const LINES_PER_SECOND: u32 = 40;
/// The longest line shown or written.
const MAX_LINE: usize = 2000;
/// Log files kept per runtime.
const LOGS_KEPT: usize = 10;

/// Keep a console program from opening a console window of its own.
pub fn no_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// A runtime that was started and may still be running.
pub struct Running {
    pub label: &'static str,
    pub log: PathBuf,
    child: Arc<Mutex<Child>>,
    ended: Arc<AtomicBool>,
}

impl Running {
    pub fn is_running(&self) -> bool {
        !self.ended.load(Ordering::SeqCst)
    }

    /// Stop the runtime's process. The game it runs ends with it.
    pub fn stop(&self) {
        if self.is_running() {
            let _ = self.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
}

impl Drop for Running {
    /// The launcher holds the pipes the runtime writes to, so a runtime is not left behind.
    fn drop(&mut self) {
        self.stop();
    }
}

/// Delete all but the newest logs of one runtime.
fn prune(folder: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut logs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".log"))
        })
        .collect();
    logs.sort();
    let extra = logs.len().saturating_sub(LOGS_KEPT);
    for old in logs.into_iter().take(extra) {
        let _ = std::fs::remove_file(old);
    }
}

struct Output {
    label: &'static str,
    sink: Sink,
    file: Mutex<File>,
    /// The second being counted, and the lines shown and held back in it.
    rate: Mutex<(Instant, u32, u32)>,
}

impl Output {
    fn line(&self, text: &str, level: Level) {
        let text: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_LINE)
            .collect();
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            let _ = writeln!(file, "{text}");
        }
        let held = {
            let mut rate = self.rate.lock().unwrap_or_else(|e| e.into_inner());
            if rate.0.elapsed() >= Duration::from_secs(1) {
                let held = rate.2;
                *rate = (Instant::now(), 0, 0);
                if held > 0 {
                    self.say(
                        Level::Info,
                        format!("({held} more line(s) are in the log file)"),
                    );
                }
            }
            if rate.1 >= LINES_PER_SECOND {
                rate.2 += 1;
                true
            } else {
                rate.1 += 1;
                false
            }
        };
        if !held {
            self.say(level, text);
        }
    }

    fn say(&self, level: Level, text: String) {
        (self.sink)(Event::Log {
            level,
            text: format!("[{}] {text}", self.label),
        });
    }

    fn copy(self: Arc<Self>, stream: impl Read + Send + 'static, level: Level) {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut bytes = Vec::new();
            // Lines are read as bytes: a runtime's output need not be valid UTF-8.
            while matches!(reader.read_until(b'\n', &mut bytes), Ok(n) if n > 0) {
                let text = String::from_utf8_lossy(&bytes);
                self.line(text.trim_end_matches(['\r', '\n']), level);
                bytes.clear();
            }
        });
    }
}

/// Start what `plan` describes. `logs` is the launcher's own log folder, and
/// `ended` is called once with the exit code when the process is gone.
pub fn start(
    plan: &LaunchPlan,
    label: &'static str,
    logs: &Path,
    stamp: u64,
    sink: Sink,
    ended: impl FnOnce(Option<i32>) + Send + 'static,
) -> Result<Running, String> {
    for folder in &plan.create_dirs {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("could not make {}: {e}", folder.display()))?;
    }
    std::fs::create_dir_all(logs).map_err(|e| format!("could not make the log folder: {e}"))?;
    let prefix = format!("runtime-{}-", label.to_ascii_lowercase().replace(' ', "-"));
    let log = logs.join(format!("{prefix}{stamp}.log"));
    let mut file =
        File::create(&log).map_err(|e| format!("could not write {}: {e}", log.display()))?;
    let _ = writeln!(
        file,
        "# started by the SixM launcher: {}",
        plan.command_line()
    );
    for (key, value) in &plan.env {
        let _ = writeln!(file, "# {key}={value}");
    }
    prune(logs, &prefix);

    let mut command = Command::new(&plan.program);
    command
        .args(&plan.args)
        .envs(plan.env.iter().map(|(key, value)| (key, value)))
        .current_dir(&plan.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("{} did not start: {e}", plan.program.display()))?;

    let output = Arc::new(Output {
        label,
        sink,
        file: Mutex::new(file),
        rate: Mutex::new((Instant::now(), 0, 0)),
    });
    if let Some(stdout) = child.stdout.take() {
        output.clone().copy(stdout, Level::Info);
    }
    if let Some(stderr) = child.stderr.take() {
        // Programs log to stderr as a matter of course; it is not an error by itself.
        output.clone().copy(stderr, Level::Info);
    }

    let child = Arc::new(Mutex::new(child));
    let flag = Arc::new(AtomicBool::new(false));
    let (watched, done) = (child.clone(), flag.clone());
    std::thread::spawn(move || {
        let code = loop {
            let status = watched.lock().unwrap_or_else(|e| e.into_inner()).try_wait();
            match status {
                Ok(Some(status)) => break status.code(),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break None,
            }
        };
        // Let the last lines through before saying it ended.
        std::thread::sleep(Duration::from_millis(150));
        done.store(true, Ordering::SeqCst);
        output.say(
            if code == Some(0) {
                Level::Info
            } else {
                Level::Warn
            },
            match code {
                Some(code) => format!("ended with code {code}"),
                None => "ended".to_string(),
            },
        );
        ended(code);
    });

    Ok(Running {
        label,
        log,
        child,
        ended: flag,
    })
}
