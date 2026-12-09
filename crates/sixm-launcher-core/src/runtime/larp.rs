//! The `larp` family as runtimes: LARP (LarpCity) and the GIMZZY build of it.
//!
//! Both are separate, GPL-3.0-or-later programs that run an Xbox Series title
//! on Windows from files the player supplies. SixM contains none of their
//! code and none of the game. This module only knows how a package is laid
//! out on disk and how its command line is spelled, both read from the public
//! sources (<https://github.com/larpcity/larp> at its 1.3 line, and a source
//! mirror of GIMZZY 3.0):
//!
//! - the program is `larp.exe`, in the package's `bin` folder or beside it;
//! - `larp run <title exe> [--console series-x|series-s] --execute` starts the title;
//! - `LARP_GAME_DIR`, `LARP_CACHE_DIR` and `LARP_DATA_DIR` say where the game,
//!   the layer's cache and its saved data are;
//! - LARP loads the mods in its own `mods` folders unless `LARP_NO_MODS=1`;
//!   the GIMZZY source that was read has no mod loader;
//! - a release package says which release it is in `BUILD.txt`, and LARP's
//!   setup script writes the chosen game folder to `game-dir.txt`.
//!
//! Looking for a package only reads files; the program is run only when the
//! player starts it. None of this has been run against a real package: see
//! `docs/runtimes.md`.

use std::path::{Path, PathBuf};

use super::{GameRuntime, Install, LaunchPlan, Problem, Report, RuntimeSettings};

/// Which build of `larp` a runtime stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// LARP as published by LarpCity.
    LarpCity,
    /// The GIMZZY build.
    Gimzzy,
}

pub struct LarpFamily(pub Flavor);

/// LARP.
pub static LARP: LarpFamily = LarpFamily(Flavor::LarpCity);
/// The GIMZZY build of LARP.
pub static GIMZZY: LarpFamily = LarpFamily(Flavor::Gimzzy);

/// The program's file name.
pub const PROGRAM: &str = if cfg!(windows) { "larp.exe" } else { "larp" };
/// The title's executable the program is pointed at, by both projects' documentation.
pub const TITLE_EXE: &str = "game_scarlett_master.exe";
/// The console models `--console` takes.
pub const PROFILES: &[&str] = &["series-x", "series-s"];
/// The file a GIMZZY package carries beside its licence.
pub const GIMZZY_MARK: &str = "COPYRIGHT-GIMZZY.txt";

/// The release lines whose command line was read, per flavor: lowest and highest major version.
fn known_majors(flavor: Flavor) -> (u64, u64) {
    match flavor {
        Flavor::LarpCity => (1, 1),
        Flavor::Gimzzy => (3, 4),
    }
}

/// The program inside a package folder: in `bin`, or beside the folder's other files.
fn program_in(root: &Path) -> Option<PathBuf> {
    [root.join("bin").join(PROGRAM), root.join(PROGRAM)]
        .into_iter()
        .find(|program| program.is_file())
}

/// The package that `path` names: its folder, its `bin` folder or the program itself.
/// Returns the package folder and the program.
pub fn package_from(path: &Path) -> Option<(PathBuf, PathBuf)> {
    if path.is_file() {
        if path.file_name()? != PROGRAM {
            return None;
        }
        let folder = path.parent()?;
        let root = if folder.file_name().is_some_and(|name| name == "bin") {
            folder.parent()?
        } else {
            folder
        };
        return Some((root.to_path_buf(), path.to_path_buf()));
    }
    if path.file_name().is_some_and(|name| name == "bin") {
        let program = path.join(PROGRAM);
        if program.is_file() {
            return Some((path.parent()?.to_path_buf(), program));
        }
    }
    program_in(path).map(|program| (path.to_path_buf(), program))
}

/// Folders where people usually unpack a package.
fn usual_places() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    if let Some(home) = home.map(PathBuf::from) {
        bases.push(home.join("Downloads"));
        bases.push(home.join("Desktop"));
        bases.push(home.join("Games"));
        bases.push(home);
    }
    if cfg!(windows) {
        bases.push(PathBuf::from("C:\\"));
        bases.push(PathBuf::from("C:\\Games"));
    }
    bases
        .into_iter()
        .flat_map(|base| [base.join("Larp"), base.join("larp")])
        .collect()
}

/// The first `1.2.3` in a text, with the word it stands in: `1.3.1` and
/// `v1.3.1-rc.2` out of `LarpCity v1.3.1-rc.2`.
pub fn parse_version(text: &str) -> Option<((u64, u64, u64), String)> {
    for word in text.split_whitespace() {
        let Some(start) = word.find(|c: char| c.is_ascii_digit()) else {
            continue;
        };
        let digits: String = word[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let numbers: Vec<_> = digits
            .trim_end_matches('.')
            .split('.')
            .map(|part| part.parse::<u64>())
            .collect();
        if let [Ok(major), Ok(minor), Ok(patch)] = numbers[..] {
            let name: String = word
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
                .take(48)
                .collect();
            return Some(((major, minor, patch), name));
        }
    }
    None
}

/// What a package's `BUILD.txt` says its release is.
fn release_of(root: &Path) -> Option<((u64, u64, u64), String)> {
    let text = std::fs::read(root.join("BUILD.txt")).ok()?;
    let text = String::from_utf8_lossy(&text[..text.len().min(4096)]).into_owned();
    parse_version(&text)
}

/// The game folder LARP's own setup script saved, if it saved one.
fn saved_game_dir(root: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(root.join("game-dir.txt")).ok()?;
    let line = text
        .trim_start_matches('\u{feff}')
        .lines()
        .next()?
        .trim()
        .trim_matches('"');
    (!line.is_empty()).then(|| PathBuf::from(line))
}

/// How many mod files LARP would load from the package's own `mods` folder.
fn count_mods(root: &Path) -> usize {
    std::fs::read_dir(root.join("mods"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry.path().extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi")
                    })
                })
                .count()
        })
        .unwrap_or(0)
}

impl LarpFamily {
    /// The variable that can name where this runtime is.
    pub fn root_variable(&self) -> &'static str {
        match self.0 {
            Flavor::LarpCity => "SIXM_LARP_ROOT",
            Flavor::Gimzzy => "SIXM_GIMZZY_ROOT",
        }
    }

    fn is_this_flavor(&self, root: &Path) -> bool {
        root.join(GIMZZY_MARK).is_file() == (self.0 == Flavor::Gimzzy)
    }
}

impl GameRuntime for LarpFamily {
    fn id(&self) -> &'static str {
        match self.0 {
            Flavor::LarpCity => "larp",
            Flavor::Gimzzy => "gimzzy",
        }
    }

    fn name(&self) -> &'static str {
        match self.0 {
            Flavor::LarpCity => "LARP",
            Flavor::Gimzzy => "GIMZZY larp",
        }
    }

    fn profiles(&self) -> &'static [&'static str] {
        PROFILES
    }

    fn inspect(&self, settings: &RuntimeSettings) -> Report {
        let mut report = Report {
            runtime: self.name(),
            install: None,
            problems: Vec::new(),
            notes: Vec::new(),
        };

        let package = if !settings.path.is_empty() {
            let package = package_from(Path::new(&settings.path));
            if package.is_none() {
                report.problems.push(Problem::blocks(format!(
                    "there is no {PROGRAM} at {}. Change the folder with: runtime path <folder>",
                    settings.path
                )));
            }
            package
        } else {
            // Without a folder from the player, only a package of this flavor is taken.
            let named = std::env::var_os(self.root_variable()).map(PathBuf::from);
            let found = named
                .into_iter()
                .chain(usual_places())
                .filter_map(|place| package_from(&place))
                .find(|(root, _)| self.is_this_flavor(root));
            if found.is_none() {
                report.problems.push(Problem::blocks(format!(
                    "{} was not found in the usual places. Say where it is with: runtime path <folder>",
                    self.name()
                )));
            }
            found
        };
        let Some((root, program)) = package else {
            return report;
        };

        if !self.is_this_flavor(&root) {
            report.problems.push(Problem::warns(match self.0 {
                Flavor::LarpCity => format!(
                    "this folder holds {GIMZZY_MARK}, so it looks like the GIMZZY build. If it is, choose it with: runtime use gimzzy"
                ),
                Flavor::Gimzzy => format!(
                    "this folder has no {GIMZZY_MARK}, so it may not be the GIMZZY build. For LARP itself: runtime use larp"
                ),
            }));
        }

        let version = match release_of(&root) {
            Some(((major, _, _), name)) => {
                let (lowest, highest) = known_majors(self.0);
                if major < lowest || major > highest {
                    report.problems.push(Problem::warns(format!(
                        "this is release {name}. SixM knows the command line of {} {}, so starting it may not work",
                        self.name(),
                        if lowest == highest {
                            format!("{lowest}.x")
                        } else {
                            format!("{lowest}.x to {highest}.x")
                        }
                    )));
                }
                Some(name)
            }
            None => {
                report.problems.push(Problem::warns(
                    "the package does not say which release it is (no version in BUILD.txt), so it cannot be checked. A build you compiled yourself has none",
                ));
                None
            }
        };

        let chosen = if settings.game_dir.is_empty() {
            saved_game_dir(&root)
        } else {
            Some(PathBuf::from(&settings.game_dir))
        };
        let game_dir = match chosen {
            None => {
                report.problems.push(Problem::blocks(
                    "no game folder is set. Point at your own copy of the game with: runtime game <folder>",
                ));
                None
            }
            Some(dir) if dir.join(TITLE_EXE).is_file() => Some(dir),
            Some(dir) => {
                report.problems.push(Problem::blocks(format!(
                    "{} does not hold {TITLE_EXE}. Change it with: runtime game <folder>",
                    dir.display()
                )));
                None
            }
        };

        match self.0 {
            Flavor::Gimzzy => report.notes.push(
                "The GIMZZY source that SixM's authors read has no mod loader, so runtime mods changes nothing here."
                    .to_string(),
            ),
            Flavor::LarpCity if settings.no_mods => report.notes.push(
                "LARP is asked not to load mods (runtime mods on to allow them).".to_string(),
            ),
            Flavor::LarpCity => {
                let mods = count_mods(&root);
                if mods > 0 {
                    report.notes.push(format!(
                        "LARP will load {mods} mod file(s) from its mods folder. They are not SixM's and SixM does not check them."
                    ));
                }
            }
        }
        report.install = Some(Install {
            root,
            program,
            version,
            game_dir,
        });
        report
    }

    fn plan(&self, install: &Install, settings: &RuntimeSettings) -> Result<LaunchPlan, String> {
        let game_dir = install
            .game_dir
            .as_ref()
            .ok_or_else(|| "no game folder is set".to_string())?;
        let text = |path: &Path| path.display().to_string();
        let mut args = vec!["run".to_string(), text(&game_dir.join(TITLE_EXE))];
        if !settings.profile.is_empty() {
            if !PROFILES.contains(&settings.profile.as_str()) {
                return Err(format!("{} is not a console model", settings.profile));
            }
            args.push("--console".to_string());
            args.push(settings.profile.clone());
        }
        args.push("--execute".to_string());

        let cache = install.root.join("cache");
        let data = install.root.join("data");
        let mut env = vec![
            ("LARP_GAME_DIR".to_string(), text(game_dir)),
            ("LARP_CACHE_DIR".to_string(), text(&cache)),
            ("LARP_DATA_DIR".to_string(), text(&data)),
        ];
        // Parts of a full package. Named only when they are there, as LARP's own scripts do.
        for (variable, folder) in [
            ("LARP_DLSS_PATH", "dlss"),
            ("LARP_FSR_PATH", "fsr"),
            ("LARP_SHADER_REPLACE", "shader-replace"),
        ] {
            let path = install.root.join("bin").join(folder);
            if path.is_dir() {
                env.push((variable.to_string(), text(&path)));
            }
        }
        if settings.no_mods && self.0 == Flavor::LarpCity {
            env.push(("LARP_NO_MODS".to_string(), "1".to_string()));
        }
        Ok(LaunchPlan {
            program: install.program.clone(),
            args,
            env,
            cwd: install.root.clone(),
            create_dirs: vec![cache, data],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sixm-larp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_release_name_is_found_in_what_a_package_says() {
        let v = |text: &str| parse_version(text);
        assert_eq!(v("1.3.1"), Some(((1, 3, 1), "1.3.1".into())));
        assert_eq!(
            v("LarpCity v1.3.1-rc.2\n"),
            Some(((1, 3, 1), "v1.3.1-rc.2".into()))
        );
        assert_eq!(
            v("build: linux-v1.3.0"),
            Some(((1, 3, 0), "linux-v1.3.0".into()))
        );
        assert_eq!(v("GIMZZY larp 4.0.0."), Some(((4, 0, 0), "4.0.0.".into())));
        for bad in ["", "larp", "dev", "larp 1.3", "one.two.three", "1.2.3.4"] {
            assert_eq!(v(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_package_is_named_by_its_folder_its_bin_folder_or_its_program() {
        let root = scratch("root");
        assert_eq!(package_from(&root), None);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join(PROGRAM);
        std::fs::write(&program, b"").unwrap();
        let expected = Some((root.clone(), program.clone()));
        assert_eq!(package_from(&root), expected);
        assert_eq!(package_from(&bin), expected);
        assert_eq!(package_from(&program), expected);
        assert_eq!(package_from(&root.join("nowhere")), None);

        // A build somebody compiled: the program beside its licence, no bin folder.
        let flat = scratch("flat");
        let program = flat.join(PROGRAM);
        std::fs::write(&program, b"").unwrap();
        assert_eq!(package_from(&flat), Some((flat.clone(), program.clone())));
        assert_eq!(package_from(&program), Some((flat.clone(), program)));
        std::fs::write(flat.join("other.exe"), b"").unwrap();
        assert_eq!(package_from(&flat.join("other.exe")), None);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&flat);
    }

    #[test]
    fn the_plan_spells_the_command_line_and_environment() {
        let root = scratch("plan");
        std::fs::create_dir_all(root.join("bin").join("dlss")).unwrap();
        let install = Install {
            root: root.clone(),
            program: root.join("bin").join(PROGRAM),
            version: None,
            game_dir: Some(root.join("my game")),
        };
        let mut settings = RuntimeSettings::default();
        let plan = LARP.plan(&install, &settings).unwrap();
        let exe = root.join("my game").join(TITLE_EXE).display().to_string();
        assert_eq!(plan.args, ["run", exe.as_str(), "--execute"]);
        assert_eq!(plan.cwd, root);
        assert_eq!(plan.create_dirs, [root.join("cache"), root.join("data")]);
        let value = |name: &str| {
            plan.env
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            value("LARP_GAME_DIR"),
            Some(root.join("my game").display().to_string())
        );
        assert_eq!(
            value("LARP_CACHE_DIR"),
            Some(root.join("cache").display().to_string())
        );
        assert!(value("LARP_DLSS_PATH").is_some());
        assert_eq!(value("LARP_FSR_PATH"), None);
        assert_eq!(value("LARP_NO_MODS"), None);
        assert!(plan.command_line().contains(&format!("\"{exe}\"")));
        // Nothing but the folders and the mods switch is ever set.
        assert!(plan
            .env
            .iter()
            .all(|(key, _)| key.starts_with("LARP_") && key != "LARP_OWNED"));

        settings.profile = "series-s".into();
        settings.no_mods = true;
        let plan = LARP.plan(&install, &settings).unwrap();
        assert_eq!(
            plan.args,
            ["run", exe.as_str(), "--console", "series-s", "--execute"]
        );
        assert!(plan
            .env
            .contains(&("LARP_NO_MODS".to_string(), "1".to_string())));
        // GIMZZY has no mods switch to set.
        let plan = GIMZZY.plan(&install, &settings).unwrap();
        assert!(plan.env.iter().all(|(key, _)| key != "LARP_NO_MODS"));

        settings.profile = "series-z".into();
        assert!(LARP.plan(&install, &settings).is_err());
        let no_game = Install {
            game_dir: None,
            ..install
        };
        assert!(LARP.plan(&no_game, &RuntimeSettings::default()).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn inspecting_reads_files_and_says_what_is_missing() {
        let root = scratch("inspect");
        let game = scratch("inspect-game");
        let mut settings = RuntimeSettings {
            kind: "larp".into(),
            path: root.display().to_string(),
            ..RuntimeSettings::default()
        };
        let report = LARP.inspect(&settings);
        assert!(report.install.is_none() && !report.ready());

        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join(PROGRAM), b"").unwrap();
        let report = LARP.inspect(&settings);
        assert!(!report.ready());
        let text = report.describe();
        assert!(text.contains("no game folder is set"), "{text}");
        assert!(text.contains("does not say which release"), "{text}");

        // The folder LARP's own setup saved is used when the player named none.
        std::fs::write(
            root.join("game-dir.txt"),
            format!("\u{feff}\"{}\"\r\n", game.display()),
        )
        .unwrap();
        assert!(LARP.inspect(&settings).describe().contains(TITLE_EXE));
        std::fs::write(game.join(TITLE_EXE), b"").unwrap();
        std::fs::write(root.join("BUILD.txt"), "LarpCity v1.3.1-rc.2\n").unwrap();
        std::fs::create_dir_all(root.join("mods")).unwrap();
        std::fs::write(root.join("mods").join("a.ASI"), b"").unwrap();
        std::fs::write(root.join("mods").join("readme.txt"), b"").unwrap();
        let report = LARP.inspect(&settings);
        assert!(report.ready(), "{}", report.describe());
        assert!(report.problems.is_empty(), "{}", report.describe());
        let install = report.install.clone().unwrap();
        assert_eq!(install.version.as_deref(), Some("v1.3.1-rc.2"));
        assert_eq!(install.game_dir, Some(game.clone()));
        assert!(report.describe().contains("1 mod file(s)"));

        // A release from a line nobody read is a warning, not a refusal.
        std::fs::write(root.join("BUILD.txt"), "v2.0.0").unwrap();
        let report = LARP.inspect(&settings);
        assert!(report.ready());
        assert!(report.describe().contains("release v2.0.0"));

        // The other flavor is told apart by its copyright file.
        assert!(GIMZZY
            .inspect(&settings)
            .describe()
            .contains("may not be the GIMZZY build"));
        std::fs::write(root.join(GIMZZY_MARK), b"").unwrap();
        assert!(LARP
            .inspect(&settings)
            .describe()
            .contains("runtime use gimzzy"));
        std::fs::write(root.join("BUILD.txt"), "4.0.0").unwrap();
        let report = GIMZZY.inspect(&settings);
        assert!(
            report.ready() && report.problems.is_empty(),
            "{}",
            report.describe()
        );

        settings.game_dir = root.display().to_string();
        assert!(!LARP.inspect(&settings).ready());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&game);
    }
}
