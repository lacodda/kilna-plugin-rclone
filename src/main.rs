//! kilna-plugin-rclone: keeps a kilna space's files in what rclone reaches.
//!
//! A kilna storage plugin: an executable named `kilna-plugin-*`, run once
//! per call. `--manifest` names the service; `run` reads one storage command
//! from stdin - `put`, `get`, `list`, `stat`, `remove`, `cancel`, `move` or
//! `prune` - does it with the rclone installed on this machine, under the
//! sign-ins rclone keeps, and answers on stdout with what rclone lists. The
//! plugin keeps no password and no state of its own.

mod protocol;
mod rclone;
mod storage;
mod words;

use std::io::Read;
use std::process::ExitCode;

use protocol::{Invocation, Outcome};
use rclone::Rclone;
use words::Words;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--manifest") => {
            println!("{}", protocol::manifest());
            ExitCode::SUCCESS
        }
        Some("run") => match serde_json::to_string(&run()) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(cause) => {
                eprintln!("could not write the outcome: {cause}");
                ExitCode::FAILURE
            }
        },
        Some("--version") => {
            println!("kilna-plugin-rclone {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "kilna-plugin-rclone {}: a kilna plugin. kilna runs it as `--manifest` and `run`.",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::from(2)
        }
    }
}

/// One call: read, do, answer. A failure is answered as `error`, in words a
/// person can act on, rather than as a crash.
fn run() -> Outcome {
    let mut input = String::new();
    if let Err(cause) = std::io::stdin().read_to_string(&mut input) {
        return Outcome::failed(format!("could not read the invocation: {cause}"));
    }
    let invocation: Invocation = match serde_json::from_str(&input) {
        Ok(invocation) => invocation,
        Err(cause) => return Outcome::failed(format!("could not read the invocation: {cause}")),
    };
    let words = Words::of(invocation.language.as_deref());
    if invocation.target.as_deref() != Some("storage") {
        return Outcome::failed(words.unknown(&invocation.command));
    }
    Rclone::of(&invocation.settings, words)
        .and_then(|rclone| {
            storage::answer(&rclone, words, &invocation.command, &invocation.subject)
        })
        .map_or_else(Outcome::failed, Outcome::entries)
}
