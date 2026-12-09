//! Optional game runtimes: programs the launcher can start next to itself
//! while SixM is being developed.
//!
//! A runtime is somebody else's program that runs the game. The launcher only
//! finds it, checks it, starts it as a separate process and shows what it
//! prints. Nothing of SixM is loaded into it, and SixM works the same with no
//! runtime at all.
//!
//! Everything a runtime needs to answer is in [`GameRuntime`], so one can be
//! added or removed without touching the rest of the launcher. Today there is
//! the `larp` family in [`larp`]: LARP and the GIMZZY build of it. An official
//! PC release of the game would be another.

pub mod larp;
pub mod process;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the player chose about runtimes. Part of the launcher's settings file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimeSettings {
    /// Which runtime to use: a [`GameRuntime::id`], or empty for none.
    pub kind: String,
    /// Where the runtime is installed. Empty: look in the usual places.
    pub path: String,
    /// The folder holding the player's own copy of the game. Empty: ask the runtime's own setup.
    pub game_dir: String,
    /// One of [`GameRuntime::profiles`]. Empty: the runtime's own default.
    pub profile: String,
    /// Ask the runtime not to load the mods in its own folders.
    pub no_mods: bool,
}

impl RuntimeSettings {
    /// Bring every field within its limits.
    pub fn tidy(&mut self) {
        const MAX_PATH: usize = 1024;
        let clean = |text: &str| -> String {
            text.trim()
                .trim_matches('"')
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_PATH)
                .collect()
        };
        self.kind = self.kind.trim().to_ascii_lowercase();
        self.path = clean(&self.path);
        self.game_dir = clean(&self.game_dir);
        self.profile = self.profile.trim().to_ascii_lowercase();
        match find(&self.kind) {
            Some(runtime) => {
                if !runtime.profiles().contains(&self.profile.as_str()) {
                    self.profile.clear();
                }
            }
            None => {
                self.kind.clear();
                self.profile.clear();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The runtime cannot be started until this is fixed.
    Blocks,
    /// It can be started; this may be why something goes wrong.
    Warns,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    pub text: String,
}

impl Problem {
    pub fn blocks(text: impl Into<String>) -> Problem {
        Problem {
            severity: Severity::Blocks,
            text: text.into(),
        }
    }

    pub fn warns(text: impl Into<String>) -> Problem {
        Problem {
            severity: Severity::Warns,
            text: text.into(),
        }
    }
}

/// A runtime found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    /// The runtime's own folder.
    pub root: PathBuf,
    /// The program that is started.
    pub program: PathBuf,
    /// What the program said its version is, if it said.
    pub version: Option<String>,
    /// The game folder, once one is known and holds what the runtime starts.
    pub game_dir: Option<PathBuf>,
}

/// What looking for a runtime found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub runtime: &'static str,
    pub install: Option<Install>,
    pub problems: Vec<Problem>,
    /// Things worth knowing that are not problems.
    pub notes: Vec<String>,
}

impl Report {
    /// Nothing stops the runtime from being started.
    pub fn ready(&self) -> bool {
        self.install.is_some() && !self.problems.iter().any(|p| p.severity == Severity::Blocks)
    }

    /// The report as lines for the console.
    pub fn describe(&self) -> String {
        let mut lines = Vec::new();
        match &self.install {
            Some(install) => {
                lines.push(format!(
                    "{}: found at {}{}",
                    self.runtime,
                    install.root.display(),
                    match &install.version {
                        Some(version) => format!(" (version {version})"),
                        None => " (version unknown)".to_string(),
                    }
                ));
                if let Some(game) = &install.game_dir {
                    lines.push(format!("  game folder: {}", game.display()));
                }
            }
            None => lines.push(format!("{}: not found", self.runtime)),
        }
        for problem in &self.problems {
            lines.push(format!(
                "  {}: {}",
                match problem.severity {
                    Severity::Blocks => "cannot start",
                    Severity::Warns => "warning",
                },
                problem.text
            ));
        }
        for note in &self.notes {
            lines.push(format!("  {note}"));
        }
        lines.push(
            if self.ready() {
                "  Ready. Start it with: runtime start"
            } else {
                "  Not ready."
            }
            .to_string(),
        );
        lines.join("\n")
    }
}

/// How to start a runtime: data only, so it can be checked without starting anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Environment variables added to the launcher's own.
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    /// Folders the runtime expects to exist. They are the runtime's own, never the game's.
    pub create_dirs: Vec<PathBuf>,
}

impl LaunchPlan {
    /// The command line as a person would type it, for the log.
    pub fn command_line(&self) -> String {
        let mut text = self.program.display().to_string();
        for arg in &self.args {
            if arg.contains(' ') {
                text.push_str(&format!(" \"{arg}\""));
            } else {
                text.push_str(&format!(" {arg}"));
            }
        }
        text
    }
}

/// One kind of runtime.
pub trait GameRuntime: Send + Sync {
    /// The short name used in settings and in `runtime use <id>`.
    fn id(&self) -> &'static str;
    /// The name shown to the player.
    fn name(&self) -> &'static str;
    /// The values `runtime profile` takes. Empty when there is nothing to choose.
    fn profiles(&self) -> &'static [&'static str];
    /// Find the runtime and say what is wrong with it. Changes nothing on disk.
    fn inspect(&self, settings: &RuntimeSettings) -> Report;
    /// How to start an install that [`GameRuntime::inspect`] found ready.
    fn plan(&self, install: &Install, settings: &RuntimeSettings) -> Result<LaunchPlan, String>;
}

static KNOWN: &[&dyn GameRuntime] = &[&larp::LARP, &larp::GIMZZY];

/// Every runtime this launcher knows.
pub fn known() -> &'static [&'static dyn GameRuntime] {
    KNOWN
}

pub fn find(id: &str) -> Option<&'static dyn GameRuntime> {
    KNOWN.iter().copied().find(|runtime| runtime.id() == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_only_what_a_known_runtime_accepts() {
        let mut settings = RuntimeSettings {
            kind: " LARP ".into(),
            path: "  \"C:\\Games\\Larp\"  ".into(),
            game_dir: "D:\\game\u{7}".into(),
            profile: "Series-S".into(),
            no_mods: true,
        };
        settings.tidy();
        assert_eq!(settings.kind, "larp");
        assert_eq!(settings.path, "C:\\Games\\Larp");
        assert_eq!(settings.game_dir, "D:\\game");
        assert_eq!(settings.profile, "series-s");

        settings.profile = "playstation".into();
        settings.tidy();
        assert_eq!(settings.profile, "");

        settings.kind = "something-else".into();
        settings.profile = "series-x".into();
        settings.tidy();
        assert_eq!(settings.kind, "");
        assert_eq!(settings.profile, "");
    }

    #[test]
    fn a_report_is_ready_only_without_blocking_problems() {
        let install = Install {
            root: "root".into(),
            program: "root/bin/x".into(),
            version: Some("1.0.0".into()),
            game_dir: Some("game".into()),
        };
        let mut report = Report {
            runtime: "Test",
            install: Some(install),
            problems: vec![Problem::warns("old")],
            notes: vec!["a note".into()],
        };
        assert!(report.ready());
        assert!(report.describe().contains("warning: old"));
        assert!(report.describe().contains("Ready."));
        report.problems.push(Problem::blocks("no game"));
        assert!(!report.ready());
        assert!(report.describe().contains("cannot start: no game"));
        report.install = None;
        report.problems.clear();
        assert!(!report.ready());
    }
}
