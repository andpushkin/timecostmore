//! `sieve config …`: server settings live in the SQLite database, managed from the command line.
use std::process::{Command, Output};

fn sieve(db: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sieve")).args(args).env("SIEVE_DB", db).env_remove("RUST_LOG").output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn settings_are_imported_changed_and_shown_from_the_database() {
    let dir = std::env::temp_dir().join(format!("sieve-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("sieve.db");
    let _ = std::fs::remove_file(&db);
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/sieve.example.toml");

    let o = sieve(&db, &["config", "show"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("listen = \"127.0.0.1:8787\""), "defaults before anything is set: {}", text(&o));

    let o = sieve(&db, &["config", "import", example]);
    assert!(o.status.success(), "{}", text(&o));
    let o = sieve(&db, &["config", "set", "ai.model", "claude-haiku-5-5"]);
    assert!(o.status.success(), "{}", text(&o));

    let shown = text(&sieve(&db, &["config", "show"]));
    assert!(shown.contains("model = \"claude-haiku-5-5\""), "{shown}");
    assert!(shown.contains("http://mautrix-whatsapp:29318"), "imported bridges kept: {shown}");

    let o = sieve(&db, &["config", "set", "ai.modle", "x"]);
    assert!(!o.status.success(), "typo must fail");
    assert!(text(&o).contains("modle"), "{}", text(&o));
    assert!(text(&sieve(&db, &["config", "show"])).contains("claude-haiku-5-5"), "a failed set changes nothing");

    let o = sieve(&db, &["config", "unset", "ai.model"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&sieve(&db, &["config", "show"])).contains("claude-haiku-5-5"));

    let o = sieve(&db, &["config", "frobnicate"]);
    assert!(!o.status.success());
    assert!(text(&o).contains("usage"), "{}", text(&o));
    let _ = std::fs::remove_dir_all(&dir);
}
