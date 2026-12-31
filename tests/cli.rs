use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

fn private_home() -> TempDir {
    let home = tempdir().unwrap();
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700)).unwrap();
    home
}

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_forge-digest"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("XDG_CONFIG_HOME", home.join("settings"))
        .env("XDG_STATE_HOME", home.join("state"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn locked_pass_skips_the_account_preserves_state_and_redacts_output() {
    let home = private_home();
    let path = home.path();
    let config = path.join("config.toml");
    fs::write(
        &config,
        "[[accounts]]\nprovider='github'\npass_entry='private/fixture'\n",
    )
    .unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let pass = path.join("pass");
    fs::write(
        &pass,
        r#"#!/bin/sh
set -eu
[ "$#" = 3 ] && [ "$1" = show ] && [ "$2" = -- ] && [ "$3" = private/fixture ] || exit 2
case "$PASSWORD_STORE_GPG_OPTS" in *'--pinentry-mode error'*) ;; *) exit 2 ;; esac
echo called >> "$HOME/lookups"
echo PRIVATE-OUTPUT
echo PRIVATE-ERROR >&2
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(pass, fs::Permissions::from_mode(0o700)).unwrap();

    output(path, &["clear"]);
    let state = path.join("state/forge-digest/state.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    snapshot["cursors"]["github.com|https://api.github.com/||Inbox"] =
        json!({"Window":{"since":123,"seen":{},"sweep":null}});
    fs::write(&state, snapshot.to_string()).unwrap();
    let config = config.to_str().unwrap();
    for action in ["list", "status", "demo"] {
        output(path, &["--config", config, action]);
    }
    assert!(!path.join("lookups").exists());
    for _ in 0..2 {
        let response = run(path, &["--config", config, "check", "--no-notify"]);
        assert_eq!(response.status.code(), Some(1));
        assert!(response.stdout.is_empty());
        let error = String::from_utf8(response.stderr).unwrap();
        assert!(
            error.contains("Pass")
                && !error.contains("PRIVATE")
                && !error.contains("private/fixture")
        );
        let after: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!(after, snapshot);
    }
    assert_eq!(
        fs::read_to_string(path.join("lookups")).unwrap(),
        "called\ncalled\n"
    );
}

fn output(home: &Path, args: &[&str]) -> String {
    let response = run(home, args);
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stderr)
    );
    String::from_utf8(response.stdout).unwrap()
}

fn json_output(home: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&output(home, args)).unwrap()
}

#[test]
fn demo_and_local_reads_do_not_require_accounts_or_create_state() {
    let home = tempdir().unwrap();
    let path = home.path();
    assert!(output(path, &["demo"]).contains("3 merged (34 commits)"));
    assert_eq!(json_output(path, &["list", "--json"]), json!([]));
    assert_eq!(
        json_output(path, &["status", "--json"]),
        json!({"unread":0, "summary":""})
    );
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    assert_eq!(run(path, &["invalid"]).status.code(), Some(2));
}

#[test]
fn list_status_and_clear_share_the_xdg_snapshot_and_preserve_checkpoints() {
    let home = tempdir().unwrap();
    let path = home.path();
    output(path, &["clear"]);
    let state = path.join("state/forge-digest/state.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert_eq!(snapshot["version"], 1);
    snapshot["unread"] = json!([{
        "kind":"issue", "id":"7", "title":"Docs", "account":"work",
        "repository":"team/project", "url":"https://example.org/team/project/issues/7"
    }]);
    snapshot["cursors"] = json!({"checkpoint":{"Head":"previous"}});
    fs::write(&state, snapshot.to_string()).unwrap();
    assert_eq!(json_output(path, &["list", "--json"]), snapshot["unread"]);
    assert!(output(path, &["list"]).contains("New issue: Docs"));
    assert_eq!(
        json_output(path, &["status", "--json"]),
        json!({"unread":1, "summary":"work · team/project\n1 new issue"})
    );
    assert_eq!(output(path, &["clear"]), "Cleared 1 local item.\n");
    let cleared: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert_eq!(cleared["cursors"], snapshot["cursors"]);
    assert_eq!(cleared["unread"], json!([]));
}

#[test]
fn tag_output_preserves_exact_ids_and_clear_keeps_the_inventory() {
    let home = tempdir().unwrap();
    let path = home.path();
    output(path, &["clear"]);
    let state = path.join("state/forge-digest/state.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    snapshot["unread"] = json!([{
        "kind":"tag", "id":"release/v2.0", "title":"release/v2.0", "account":"work",
        "repository":"team/project", "url":"https://example.org/team/project/tree/release/v2.0"
    }, {
        "kind":"tag", "id":"v1.9\u{2028}beta", "title":"v1.9 beta", "account":"work",
        "repository":"team/project", "url":"https://example.org/team/project/tree/v1.9%E2%80%A8beta"
    }, {
        "kind":"release", "id":"v1.8", "title":"v1.8", "account":"work",
        "repository":"team/project", "url":"https://example.org/team/project/releases/tag/v1.8"
    }]);
    snapshot["cursors"]["work|https://example.org/api/v3/|team/project|Tags"] = json!({
        "Tags":{
            "seen":["release/v2.0","v1.9\u{2028}beta"],"initialized":true,
            "scan":null,"pending":[],"releases":null
        }
    });
    fs::write(&state, snapshot.to_string()).unwrap();
    let json = output(path, &["list", "--json"]);
    assert!(!json.contains('\u{2028}'));
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        snapshot["unread"]
    );
    let list = output(path, &["list"]);
    assert!(list.contains("Tag: release/v2.0"));
    assert!(list.contains("https://example.org/team/project/tree/release/v2.0"));
    assert!(list.contains("Tag: v1.9 beta"));
    let summary = "work · team/project\n1 release · 2 tags";
    assert_eq!(output(path, &["status"]), format!("3 unread\n{summary}\n"));
    assert_eq!(
        json_output(path, &["status", "--json"]),
        json!({"unread":3, "summary":summary})
    );
    assert_eq!(output(path, &["clear"]), "Cleared 3 local items.\n");
    let cleared: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(cleared["cursors"], snapshot["cursors"]);
    assert_eq!(cleared["unread"], json!([]));
}

#[test]
fn authentication_errors_are_local_and_redacted() {
    let home = private_home();
    let path = home.path();
    let config = path.join("settings/forge-digest/config.toml");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(config.parent().unwrap())
        .unwrap();
    fs::write(
        &config,
        "[[accounts]]\nprovider='github'\ntoken_file='~/private/token'",
    )
    .unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let dir = path.join("private");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let token = dir.join("token");
    fs::write(&token, "PRIVATE-FIXTURE\nsecond line").unwrap();
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).unwrap();
    let result = run(path, &["check", "--no-notify"]);
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(
        result.stdout.is_empty(),
        "a failed scan cannot confirm inactivity"
    );
    assert!(stderr.contains("token_file"), "{stderr}");
    assert!(!stderr.contains("PRIVATE-FIXTURE"));
    let state = fs::read_to_string(path.join("state/forge-digest/state.json")).unwrap();
    assert!(!state.contains("PRIVATE-FIXTURE"));
}

#[test]
fn config_cannot_delegate_credentials_to_a_writable_or_linked_file() {
    let home = private_home();
    let path = home.path();
    let settings = path.join("config.toml");
    let link = path.join("link");
    symlink(&settings, &link).unwrap();
    for source in ["token_file='/unused'", "pass_entry='private/fixture'"] {
        fs::write(
            &settings,
            format!("[[accounts]]\nprovider='gitlab'\n{source}\n"),
        )
        .unwrap();
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o666)).unwrap();
        let result = run(path, &["check", "--config", settings.to_str().unwrap()]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8(result.stderr)
                .unwrap()
                .contains("authenticated configuration")
        );
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
        let result = run(path, &["check", "--config", link.to_str().unwrap()]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8(result.stderr)
                .unwrap()
                .contains("regular configuration file")
        );
    }
    assert!(!path.join("state").exists());
}

#[test]
fn corrupt_state_never_gets_overwritten_by_clear() {
    let home = tempdir().unwrap();
    let path = home.path();
    let state_dir = path.join("other");
    let args = ["--state-dir", state_dir.to_str().unwrap(), "clear"];
    output(path, &args);
    let state = state_dir.join("state.json");
    fs::write(&state, "invalid PRIVATE-FIXTURE").unwrap();
    let result = run(path, &args);
    assert_eq!(result.status.code(), Some(1));
    assert!(
        !String::from_utf8(result.stderr)
            .unwrap()
            .contains("PRIVATE-FIXTURE")
    );
    assert_eq!(
        fs::read_to_string(state).unwrap(),
        "invalid PRIVATE-FIXTURE"
    );
}
