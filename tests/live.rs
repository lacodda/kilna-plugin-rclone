//! The plugin run as kilna runs it, against a real rclone.
//!
//! Left out of an ordinary `cargo test`; run with rclone installed and the
//! remotes to try named by the environment:
//!
//! ```sh
//! KILNA_RCLONE_REMOTES="disk locked:deep" cargo test --test live -- --ignored
//! ```
//!
//! Everything it writes goes under one folder of its own, and is taken away.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn remotes() -> Vec<String> {
    std::env::var("KILNA_RCLONE_REMOTES")
        .expect("KILNA_RCLONE_REMOTES names the remotes to run against")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// One call, answered: what stdout says.
fn run_with(command: &str, subject: &Value, settings: &Value) -> Value {
    let mut plugin = Command::new(env!("CARGO_BIN_EXE_kilna-plugin-rclone"))
        .arg("run")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let call = json!({
        "command": command, "target": "storage", "subject": subject,
        "settings": settings, "language": "en",
    });
    plugin
        .stdin
        .take()
        .unwrap()
        .write_all(call.to_string().as_bytes())
        .unwrap();
    let output = plugin.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

/// One call that has to do, and the entries it answers with.
fn run(remote: &str, command: &str, subject: &Value) -> Value {
    let answer = run_with(command, subject, &json!({ "remote": remote }));
    assert_eq!(answer.get("error"), None, "{remote} {command} {subject}");
    answer.get("entries").cloned().unwrap_or(json!([]))
}

#[test]
#[ignore = "needs rclone"]
fn a_file_goes_up_moves_and_comes_back_as_it_was() {
    for remote in remotes() {
        there_and_back(&remote);
    }
}

fn there_and_back(remote: &str) {
    let run = |command: &str, subject: &Value| run(remote, command, subject);
    let top = format!("/kilna live {}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    // A name in two scripts with the signs a URL is touchy about; and
    // more bytes than one read of the disk gives.
    let name = "Ночь + 1 & 100% (ä).wav";
    let small = vec![7_u8; 1000];
    let large: Vec<u8> = (0..40_000_000_u32)
        .map(|at| u8::try_from((at ^ (at >> 11)) & 0xff).unwrap())
        .collect();
    for (step, body) in [("small", &small), ("large", &large)] {
        let local = dir.path().join(step);
        std::fs::write(&local, body).unwrap();
        let at = |folder: &str| format!("{top}/{step}/{folder}/{name}");
        let entry = |path: String| json!([{ "path": path, "size": body.len() }]);

        let put = json!({ "local": local, "remote": at("v1"), "size": body.len() });
        assert_eq!(run("put", &put), entry(at("v1")));
        assert_eq!(run("put", &put), entry(at("v1")), "asked again");
        assert_eq!(run("stat", &json!({ "remote": at("v1") })), entry(at("v1")));

        let moved = json!({ "from": at("v1"), "to": at("v1/old") });
        assert_eq!(run("move", &moved), entry(at("v1/old")));
        assert_eq!(run("stat", &json!({ "remote": at("v1") })), json!([]));

        let back = dir.path().join(format!("{step}.part"));
        run(
            "get",
            &json!({ "remote": at("v1/old"), "local": back, "size": body.len() }),
        );
        assert!(
            std::fs::read(&back).unwrap() == *body,
            "{step} came back other"
        );
    }
    let listed = run("list", &json!({ "remote": top }));
    let mut files: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry.get("folder").is_none())
        .map(|entry| entry["path"].as_str().unwrap())
        .collect();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            format!("{top}/large/v1/old/{name}"),
            format!("{top}/small/v1/old/{name}")
        ]
    );
    for file in &files {
        run("remove", &json!({ "remote": file }));
    }
    for step in ["small", "large"] {
        let folder = format!("{top}/{step}/v1/old");
        let gone = run("prune", &json!({ "remote": folder, "above": "/" }));
        // The last of them leaves the top itself empty.
        // A service that knows no folders has none left to take away.
        let count = if step == "small" { 3 } else { 4 };
        assert!(
            [0, count].contains(&gone.as_array().unwrap().len()),
            "{gone}"
        );
    }
    assert_eq!(run("stat", &json!({ "remote": top })), json!([]));
}

#[test]
#[ignore = "needs rclone"]
fn another_file_in_the_way_is_left_and_a_folder_is_never_deleted() {
    let remote = remotes().remove(0);
    let top = format!("/kilna live kept {}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("a.wav");
    let path = format!("{top}/a.wav");
    let put = |body: &[u8]| {
        std::fs::write(&local, body).unwrap();
        let subject = json!({ "local": local, "remote": path, "size": body.len() });
        run_with("put", &subject, &json!({ "remote": remote }))
    };
    put(b"tide");
    let refused = put(b"another");
    assert!(refused["error"].as_str().unwrap().contains("left as it is"));
    let folder = json!({ "remote": top });
    let refused = run_with("remove", &folder, &json!({ "remote": remote }));
    assert!(refused["error"].is_string());
    let full = run(&remote, "prune", &json!({ "remote": top, "above": "/" }));
    assert_eq!(full, json!([]));
    assert_eq!(
        run(&remote, "stat", &json!({ "remote": path })),
        json!([{ "path": path, "size": 4 }])
    );
    run(&remote, "remove", &json!({ "remote": path }));
    run(&remote, "remove", &json!({ "remote": path }));
    run(&remote, "prune", &json!({ "remote": top, "above": "/" }));
    assert_eq!(run(&remote, "list", &folder), json!([]));
}

#[test]
#[ignore = "needs rclone"]
fn a_remote_that_is_not_there_is_said_with_the_ones_that_are() {
    let known = remotes().remove(0);
    let known = known.split(':').next().unwrap();
    for settings in [json!({}), json!({ "remote": "no-such-remote" })] {
        let answer = run_with("stat", &json!({ "remote": "/a" }), &settings);
        assert_eq!(answer["stop"], "signed_out", "{answer}");
        assert!(
            answer["error"].as_str().unwrap().contains(known),
            "{answer}"
        );
    }
    let elsewhere = json!({ "remote": known, "rclone": "/no/such/folder" });
    let answer = run_with("stat", &json!({ "remote": "/a" }), &elsewhere);
    assert_eq!(answer["stop"], "signed_out");
}
