//! The storage commands kilna asks, done with rclone: the six every storage
//! plugin answers, `move` and `prune`.
//!
//! What the plugin answers is what rclone lists afterwards, never what a
//! command said it did.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::protocol::{Entry, Fault, progress};
use crate::rclone::{Rclone, Said};
use crate::words::Words;

/// How a file still on its way is called where the service keeps one: its
/// name, eight signs of rclone's, and this.
const ARRIVING: &str = ".kilna";

/// The waits before a file sent is looked for again: some services list a
/// new file a little later.
const LOOK_AGAIN: [u64; 5] = [1, 2, 4, 8, 15];

/// One thing in a listing of rclone's.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Thing {
    path: String,
    /// Less than nothing of what has no size: a folder, a Google document.
    size: i64,
    is_dir: bool,
}

/// What `rclone backend features` says, as far as it matters here.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Backend {
    features: Features,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Features {
    r#move: bool,
    copy: bool,
    can_have_empty_directories: bool,
}

/// One storage command, answered with what the cloud holds after it.
pub fn answer(
    rclone: &Rclone,
    words: Words,
    command: &str,
    subject: &Value,
) -> Result<Vec<Entry>, Fault> {
    Doing {
        rclone,
        words,
        command,
    }
    .answer(subject)
}

/// A path with nothing at its end, from `/`.
fn trimmed(remote: &str) -> String {
    format!("/{}", remote.trim_matches('/'))
}

/// The folder a path is in; empty at the top.
fn folder_of(path: &str) -> &str {
    path.rfind('/').map_or("", |cut| &path[..cut])
}

/// Where a file being brought back lands first: beside its place, under a
/// name that begins with a dot - one kilna never lists.
fn landing_of(local: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(local.file_name().unwrap_or_default());
    name.push(".rclone");
    local.with_file_name(name)
}

/// The things of a listing under `folder`, as kilna is told them: what is on
/// its way up is no file yet, and what has no size is none kilna could
/// bring back.
fn entries_of(folder: &str, things: Vec<Thing>) -> Vec<Entry> {
    let top = folder.trim_end_matches('/');
    things
        .into_iter()
        .filter_map(|thing| {
            let path = format!("{top}/{}", thing.path);
            if thing.is_dir {
                return Some(Entry::folder(path));
            }
            let size = u64::try_from(thing.size).ok()?;
            (!path.ends_with(ARRIVING)).then(|| Entry::file(path, size))
        })
        .collect()
}

struct Doing<'a> {
    rclone: &'a Rclone,
    words: Words,
    command: &'a str,
}

impl Doing<'_> {
    fn answer(&self, subject: &Value) -> Result<Vec<Entry>, Fault> {
        let words = self.words;
        let text = |field: &str| {
            subject
                .get(field)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| words.bad_subject(field))
        };
        // A path that names something: never the top itself.
        let named = |field: &str| {
            let path = trimmed(&text(field)?);
            if path == "/" {
                return Err(words.bad_subject(field));
            }
            Ok(path)
        };
        match self.command {
            "put" => self.put(Path::new(&text("local")?), &named("remote")?),
            "get" => self.get(&named("remote")?, Path::new(&text("local")?)),
            "list" => self.list(&trimmed(&text("remote")?)),
            "stat" => self.stat(&trimmed(&text("remote")?)),
            "remove" => self.remove(&named("remote")?),
            "move" => self.move_file(&named("from")?, &named("to")?),
            "prune" => self.prune(&named("remote")?, &trimmed(&text("above")?)),
            "cancel" => self.cancel(subject),
            other => Err(words.unknown(other).into()),
        }
    }

    fn failed(&self, reason: &str) -> Fault {
        self.words.failed(self.command, reason).into()
    }

    /// Why a call failed: what no file could pass is said as such.
    fn fault(&self, said: &Said) -> Fault {
        self.words.fault(self.command, self.rclone, said)
    }

    fn call(&self, args: &[&str]) -> Result<Said, Fault> {
        self.rclone
            .call(args, &mut |_| {})
            .map_err(|cause| self.failed(&cause))
    }

    /// The same, when it has to do.
    fn done(&self, args: &[&str]) -> Result<Said, Fault> {
        let said = self.call(args)?;
        if said.ok() {
            Ok(said)
        } else {
            Err(self.fault(&said))
        }
    }

    fn read<'de, T: Deserialize<'de>>(&self, out: &'de [u8]) -> Result<T, Fault> {
        serde_json::from_slice(out).map_err(|cause| self.failed(&cause.to_string()))
    }

    /// What is at `path`: a file, a folder, or nothing.
    fn at(&self, path: &str) -> Result<Option<Entry>, Fault> {
        let at = self.rclone.remote.at(path);
        let said = self.call(&["lsjson", "--stat", "--no-mimetype", &at])?;
        if said.not_found() {
            return Ok(None);
        }
        if !said.ok() {
            return Err(self.fault(&said));
        }
        let thing: Option<Thing> = self.read(&said.out)?;
        Ok(thing.map(|thing| match u64::try_from(thing.size) {
            Ok(size) if !thing.is_dir => Entry::file(path, size),
            _ => Entry::folder(path),
        }))
    }

    /// The size of the file at `path`; none when nothing is there. A folder
    /// there is a refusal: no file can take its place. One that holds
    /// nothing may be none at all: see [`Self::stat`].
    fn size_at(&self, path: &str) -> Result<Option<u64>, Fault> {
        match self.at(path)? {
            Some(there) if there.folder => match self.within(path)? {
                Some(held) if !held.is_empty() => Err(self.words.other_there(path).into()),
                _ => Ok(None),
            },
            there => Ok(there.and_then(|there| there.size)),
        }
    }

    /// What is at `remote`: a file, a folder, or nothing. A service that
    /// keeps buckets has no empty folders, though rclone finds one at any
    /// name asked about.
    fn stat(&self, remote: &str) -> Result<Vec<Entry>, Fault> {
        let there = self.at(remote)?;
        if there.as_ref().is_some_and(|there| there.folder) {
            let held = self.within(remote)?.unwrap_or_default();
            if held.is_empty() && !self.features()?.can_have_empty_directories {
                return Ok(Vec::new());
            }
        }
        Ok(there.into_iter().collect())
    }

    /// What the service can do by itself.
    fn features(&self) -> Result<Features, Fault> {
        let said = self.done(&["backend", "features", &self.rclone.remote.at("/")])?;
        Ok(self.read::<Backend>(&said.out)?.features)
    }

    /// The things right in the folder `path`; none when it is not there.
    fn within(&self, path: &str) -> Result<Option<Vec<Thing>>, Fault> {
        let at = self.rclone.remote.at(path);
        let said = self.call(&["lsjson", "--no-modtime", "--no-mimetype", &at])?;
        if said.not_found() {
            return Ok(None);
        }
        if !said.ok() {
            return Err(self.fault(&said));
        }
        self.read(&said.out).map(Some)
    }

    /// Copy `from` to `to`, told as it goes; `more` are the flags of the way.
    fn copy(
        &self,
        from: &str,
        to: &str,
        size: u64,
        more: &[&str],
        message: &str,
    ) -> Result<(), Fault> {
        let mut args = vec!["copyto", from, to, "--stats", "500ms"];
        args.extend(more);
        #[allow(clippy::cast_precision_loss)]
        let said = self
            .rclone
            .call(&args, &mut |bytes| {
                progress(bytes as f64 / size.max(1) as f64, message);
            })
            .map_err(|cause| self.failed(&cause))?;
        if said.ok() {
            Ok(())
        } else {
            Err(self.fault(&said))
        }
    }

    /// Send `local` to `remote`, and answer with what is then listed there.
    /// A file of the same size there already is taken as this one; one of
    /// another size is left as it is.
    fn put(&self, local: &Path, remote: &str) -> Result<Vec<Entry>, Fault> {
        let size = std::fs::metadata(local)
            .map_err(|cause| self.failed(&cause.to_string()))?
            .len();
        match self.size_at(remote)? {
            Some(there) if there == size => return Ok(vec![Entry::file(remote, size)]),
            Some(_) => return Err(self.words.other_there(remote).into()),
            None => {}
        }
        self.copy(
            &local.to_string_lossy(),
            &self.rclone.remote.at(remote),
            size,
            &["--partial-suffix", ARRIVING],
            self.words.sending(),
        )?;
        self.see(remote, size)
    }

    /// See the file at `remote` at its size, waiting for a slow listing.
    fn see(&self, remote: &str, size: u64) -> Result<Vec<Entry>, Fault> {
        let mut waits = LOOK_AGAIN.iter();
        loop {
            match self.size_at(remote)? {
                Some(there) if there == size => return Ok(vec![Entry::file(remote, size)]),
                Some(_) => return Err(self.failed(self.words.arrived_other())),
                None => {}
            }
            let Some(wait) = waits.next() else {
                return Err(self.failed(self.words.arrived_other()));
            };
            std::thread::sleep(Duration::from_secs(*wait));
        }
    }

    /// Bring `remote` to `local`: beside its place first, and into it only
    /// once whole.
    fn get(&self, remote: &str, local: &Path) -> Result<Vec<Entry>, Fault> {
        let size = self
            .size_at(remote)?
            .ok_or_else(|| self.words.gone(remote))?;
        let disk = |cause: std::io::Error| self.failed(&cause.to_string());
        if let Some(folder) = local
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder).map_err(disk)?;
        }
        let landing = landing_of(local);
        let _ = std::fs::remove_file(&landing);
        let landed = self
            .copy(
                &self.rclone.remote.at(remote),
                &landing.to_string_lossy(),
                size,
                &["--inplace"],
                self.words.fetching(),
            )
            .and_then(|()| {
                let here = std::fs::metadata(&landing).map_err(disk)?.len();
                if here != size {
                    return Err(self.failed(self.words.arrived_other()));
                }
                std::fs::rename(&landing, local).map_err(disk)
            });
        if landed.is_err() {
            let _ = std::fs::remove_file(&landing);
        }
        landed.map(|()| Vec::new())
    }

    fn list(&self, remote: &str) -> Result<Vec<Entry>, Fault> {
        let at = self.rclone.remote.at(remote);
        let said = self.call(&["lsjson", "-R", "--no-modtime", "--no-mimetype", &at])?;
        if said.not_found() {
            return Ok(Vec::new());
        }
        if !said.ok() {
            return Err(self.fault(&said));
        }
        Ok(entries_of(remote, self.read(&said.out)?))
    }

    /// Delete a file, and only a file.
    fn remove(&self, remote: &str) -> Result<Vec<Entry>, Fault> {
        if self.size_at(remote)?.is_some() {
            self.done(&["deletefile", &self.rclone.remote.at(remote)])?;
        }
        Ok(Vec::new())
    }

    /// Move `from` to `to` inside the service. Never onto a file there
    /// already, which is answered as it is - and never by way of this
    /// computer, as rclone would for a service that cannot.
    fn move_file(&self, from: &str, to: &str) -> Result<Vec<Entry>, Fault> {
        if let Some(size) = self.size_at(to)? {
            return Ok(vec![Entry::file(to, size)]);
        }
        let size = self.size_at(from)?.ok_or_else(|| self.words.gone(from))?;
        let remote = &self.rclone.remote;
        let can = self.features()?;
        if !can.r#move && !can.copy {
            return Err(self.words.cannot_move(remote.name()).into());
        }
        self.done(&["moveto", &remote.at(from), &remote.at(to)])?;
        self.see(to, size)
    }

    /// Take away the folder `remote` when it holds nothing, then each one
    /// over it that this leaves empty, up to `above`, which stays. Each is
    /// asked what it holds just before it goes, and rclone's own `rmdir`
    /// takes no folder with anything in it.
    fn prune(&self, remote: &str, above: &str) -> Result<Vec<Entry>, Fault> {
        let top = format!("{}/", above.trim_end_matches('/'));
        if !remote.starts_with(&top) {
            return Err(self.words.bad_subject("above").into());
        }
        let real = self.features()?.can_have_empty_directories;
        let mut taken = Vec::new();
        let mut folder = remote;
        while folder.len() > top.len() {
            match self.within(folder)? {
                // Of a service without empty folders there is none to take:
                // it left with the last file in it.
                Some(held) if held.is_empty() && !real => {}
                Some(held) if held.is_empty() => {
                    self.done(&["rmdir", &self.rclone.remote.at(folder)])?;
                    taken.push(Entry::folder(folder));
                }
                Some(_) => break,
                None => {}
            }
            folder = folder_of(folder);
        }
        Ok(taken)
    }

    /// What kilna asks after it stopped a `put` or a `get`: what it left on
    /// the way taken away. rclone itself ended with the plugin.
    fn cancel(&self, subject: &Value) -> Result<Vec<Entry>, Fault> {
        let stopped = subject.get("command").and_then(Value::as_str);
        let of = |field: &str| {
            subject
                .get("subject")
                .and_then(|inner| inner.get(field))
                .and_then(Value::as_str)
                .filter(|text| !text.trim_matches('/').is_empty())
                .ok_or_else(|| self.words.bad_subject(field))
        };
        match stopped {
            Some("get") => {
                let _ = std::fs::remove_file(landing_of(Path::new(of("local")?)));
            }
            Some("put") => {
                let remote = trimmed(of("remote")?);
                let folder = folder_of(&remote);
                for thing in self.within(folder)?.unwrap_or_default() {
                    if !thing.is_dir && left_of(&remote[folder.len() + 1..], &thing.path) {
                        let part = format!("{folder}/{}", thing.path);
                        self.done(&["deletefile", &self.rclone.remote.at(&part)])?;
                    }
                }
            }
            _ => return Err(self.words.bad_subject("command").into()),
        }
        Ok(Vec::new())
    }
}

/// Whether `there` is what a stopped transfer of `name` left.
fn left_of(name: &str, there: &str) -> bool {
    there
        .strip_prefix(name)
        .and_then(|rest| rest.strip_suffix(ARRIVING))
        .and_then(|middle| middle.strip_prefix('.'))
        .is_some_and(|signs| signs.len() == 8 && signs.chars().all(|c| c.is_ascii_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_leaves_out_what_is_on_its_way_and_what_has_no_size() {
        let things: Vec<Thing> = serde_json::from_str(
            r#"[
                {"Path":"b","Name":"b","Size":0,"ModTime":"","IsDir":true},
                {"Path":"b/x.txt","Name":"x.txt","Size":6,"ModTime":"","IsDir":false},
                {"Path":"b/y.wav.1a2b3c4d.kilna","Name":"y","Size":6,"ModTime":"","IsDir":false},
                {"Path":"plan.docx","Name":"plan.docx","Size":-1,"ModTime":"","IsDir":false}
            ]"#,
        )
        .unwrap();
        assert_eq!(
            entries_of("/kilna", things),
            [Entry::folder("/kilna/b"), Entry::file("/kilna/b/x.txt", 6)]
        );
    }

    #[test]
    fn only_what_this_file_left_is_taken_away() {
        assert!(left_of("a.wav", "a.wav.1a2b3c4d.kilna"));
        for other in [
            "a.wav",
            "a.wav.kilna",
            "a.wav.mp3.1a2b3c4d.kilna",
            "b.wav.1a2b3c4d.kilna",
            "a.wav.1a2b3c4d.partial",
        ] {
            assert!(!left_of("a.wav", other), "{other}");
        }
    }
}
