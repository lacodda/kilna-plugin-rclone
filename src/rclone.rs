//! rclone, called one step at a time.
//!
//! rclone keeps the sign-ins, speaks to the services, and tries again what
//! they were too busy for. The plugin hands it paths and reads what it says:
//! listings as JSON on stdout, everything else as JSON lines on stderr.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::protocol::Fault;
use crate::words::Words;

/// What rclone exits with when the folder it was given is not there.
const NO_FOLDER: i32 = 3;
/// The same of a file.
const NO_FILE: i32 = 4;

/// Where in rclone's reach the space's files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// The remote, with its colon: `gdrive:`.
    name: String,
    /// The folder of it that is the cloud's top; may be empty.
    base: String,
}

impl Remote {
    /// Read `gdrive`, `gdrive:` or `gdrive:work`; none when it names nothing.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let (name, base) = text.split_once(':').unwrap_or((text, ""));
        // A dash at the front would be read as a flag.
        if name.is_empty() || name.starts_with('-') {
            return None;
        }
        Some(Self {
            name: format!("{name}:"),
            base: base.trim_end_matches('/').to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        self.name.trim_end_matches(':')
    }

    /// A path from kilna, `/kilna/take.wav`, as rclone is told it. It is
    /// told from the remote's own top: with a slash at the front, some
    /// services would read it from the top of a whole server.
    pub fn at(&self, path: &str) -> String {
        let path = path.trim_matches('/');
        let Self { name, base } = self;
        match (base.is_empty(), path.is_empty()) {
            (true, _) => format!("{name}{path}"),
            (false, true) => format!("{name}{base}"),
            (false, false) => format!("{name}{base}/{path}"),
        }
    }
}

/// One line rclone logged.
#[derive(Debug, Default, Deserialize)]
struct Line {
    #[serde(default)]
    level: String,
    #[serde(default)]
    msg: String,
    #[serde(default)]
    stats: Option<Stats>,
}

#[derive(Debug, Default, Deserialize)]
struct Stats {
    #[serde(default)]
    bytes: u64,
}

/// What one call said.
#[derive(Debug, Default)]
pub struct Said {
    pub code: i32,
    pub out: Vec<u8>,
    /// Why it failed, in rclone's words; empty when it said nothing.
    pub reason: String,
}

impl Said {
    pub fn ok(&self) -> bool {
        self.code == 0
    }

    /// Whether nothing is at the path it was given.
    pub fn not_found(&self) -> bool {
        matches!(self.code, NO_FOLDER | NO_FILE)
    }
}

/// The reason in one of rclone's lines, its own preamble taken off.
fn reason_of(message: &str) -> &str {
    let message = message.trim();
    if let Some((_, last)) = message.split_once("last error was: ") {
        return last;
    }
    if !message.starts_with("Failed to ") {
        return message;
    }
    message
        .split_once("\": ")
        .or_else(|| message.split_once(": "))
        .map_or(message, |(_, reason)| reason)
}

/// rclone on this machine, and the remote the space is kept in.
pub struct Rclone {
    program: PathBuf,
    pub remote: Remote,
}

impl Rclone {
    /// rclone as the settings name it, and the remote they name - or what is
    /// missing, and what there is to choose from.
    pub fn of(settings: &Map<String, Value>, words: Words) -> Result<Self, Fault> {
        let text = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
        };
        let candidates = candidates(text("rclone"));
        let program = candidates
            .iter()
            .find(|path| path.is_file())
            .cloned()
            .ok_or_else(|| Fault::of_settings(words.not_installed(text("rclone"))))?;
        let remote = Remote::read(text("remote"));
        let named = remote.is_some();
        let rclone = Self {
            program,
            remote: remote.unwrap_or(Remote {
                name: String::new(),
                base: String::new(),
            }),
        };
        if named {
            Ok(rclone)
        } else {
            Err(Fault::of_settings(words.no_remote(&rclone.remotes())))
        }
    }

    /// The remotes rclone knows, by name; none when it cannot say.
    pub fn remotes(&self) -> Vec<String> {
        let Ok(said) = self.call(&["listremotes"], &mut |_| {}) else {
            return Vec::new();
        };
        String::from_utf8_lossy(&said.out)
            .lines()
            .map(|line| line.trim().trim_end_matches(':').to_owned())
            .filter(|name| !name.is_empty())
            .collect()
    }

    /// Run one command, telling `on_bytes` how many bytes have gone as it
    /// says so.
    pub fn call(&self, args: &[&str], on_bytes: &mut dyn FnMut(u64)) -> Result<Said, String> {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .args(["--use-json-log", "--stats-log-level", "NOTICE"])
            // A configuration under a password is refused rather than asked
            // about: there is nobody to answer.
            .env("RCLONE_ASK_PASSWORD", "false")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        quiet(&mut command);
        let failed = |cause: std::io::Error| format!("{}: {cause}", self.program.display());
        let mut child = command.spawn().map_err(failed)?;
        let mut stdout = child.stdout.take();
        let listing = std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(stdout) = stdout.as_mut() {
                let _ = stdout.read_to_end(&mut out);
            }
            out
        });
        let mut reason = String::new();
        if let Some(stderr) = child.stderr.take() {
            let mut lines = BufReader::new(stderr);
            let mut raw = Vec::new();
            while lines
                .read_until(b'\n', &mut raw)
                .is_ok_and(|count| count > 0)
            {
                let text = String::from_utf8_lossy(&raw);
                let line = serde_json::from_str::<Line>(&text).unwrap_or_else(|_| Line {
                    // Said before the log is set up: a flag it does not know.
                    level: "critical".into(),
                    msg: text.trim().to_owned(),
                    stats: None,
                });
                if let Some(stats) = line.stats {
                    on_bytes(stats.bytes);
                } else if !line.msg.is_empty()
                    && (line.level != "notice" || line.msg.starts_with("Failed to "))
                {
                    reason = reason_of(&line.msg).to_owned();
                }
                raw.clear();
            }
        }
        let status = child.wait().map_err(failed)?;
        Ok(Said {
            code: status.code().unwrap_or(-1),
            out: listing.join().unwrap_or_default(),
            reason,
        })
    }
}

/// Where rclone may be: in the folder set, or on the PATH and where the
/// installers put it - a program started from a menu is not given the PATH a
/// terminal has.
fn candidates(folder: &str) -> Vec<PathBuf> {
    let program = if cfg!(windows) {
        "rclone.exe"
    } else {
        "rclone"
    };
    if !folder.is_empty() {
        let set = Path::new(folder);
        // The program itself, named instead of its folder.
        return vec![set.join(program), set.to_path_buf()];
    }
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let mut under = |base: &str, steps: &[&str]| {
        if let Some(base) = std::env::var_os(base) {
            folders.extend(steps.iter().map(|step| Path::new(&base).join(step)));
        }
    };
    if cfg!(windows) {
        under("LOCALAPPDATA", &["Microsoft/WinGet/Links"]);
        under("USERPROFILE", &["scoop/shims"]);
        under("ProgramData", &["chocolatey/bin"]);
        under("ProgramFiles", &["rclone"]);
    } else {
        under("HOME", &[".local/bin", "bin"]);
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    folders
        .into_iter()
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(program))
        .collect()
}

/// No console window for rclone on Windows.
#[cfg(windows)]
fn quiet(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn quiet(_: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_told_from_the_top_the_remote_names() {
        let at = |remote: &str, path: &str| Remote::read(remote).unwrap().at(path);
        assert_eq!(at("gdrive", "/kilna/a.wav"), "gdrive:kilna/a.wav");
        assert_eq!(at(" gdrive: ", "/"), "gdrive:");
        assert_eq!(at("nas:/files/", "/a.wav"), "nas:/files/a.wav");
        assert_eq!(at("nas:work", "/"), "nas:work");
        assert_eq!(Remote::read("nas:work").unwrap().name(), "nas");
        for nothing in ["", "  ", ":", "--config=x"] {
            assert_eq!(Remote::read(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn a_reason_comes_without_what_rclone_was_doing() {
        for (message, reason) in [
            (
                "Failed to lsjson: directory not found",
                "directory not found",
            ),
            (
                "Failed to lsjson with 2 errors: last error was: error in ListJSON: no",
                "error in ListJSON: no",
            ),
            (
                "Failed to create file system for \"gd:a\": couldn't fetch token",
                "couldn't fetch token",
            ),
            (
                "unknown flag: --partial-suffix",
                "unknown flag: --partial-suffix",
            ),
        ] {
            assert_eq!(reason_of(message), reason);
        }
    }

    #[test]
    fn a_folder_set_is_the_only_place_looked() {
        let found = candidates("/opt/tools");
        assert!(found.iter().all(|path| path.starts_with("/opt/tools")));
        assert!(candidates("").iter().all(|path| path.is_absolute()));
    }
}
