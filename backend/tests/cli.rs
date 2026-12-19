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

fn sieve_with_input(db: &std::path::Path, args: &[&str], input: &str) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_sieve"))
        .args(args)
        .env("SIEVE_DB", db)
        .env_remove("RUST_LOG")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn the_super_account_is_made_from_the_command_line() {
    let dir = std::env::temp_dir().join(format!("sieve-cli-admin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("sieve.db");
    let _ = std::fs::remove_file(&db);

    let o = sieve_with_input(&db, &["admin", "add", "Boss@X.io"], "short\n");
    assert!(!o.status.success(), "password too short: {}", text(&o));
    let o = sieve_with_input(&db, &["admin", "add", "Boss@X.io"], "correct-horse-battery\n");
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("correct-horse-battery"), "the password is never printed");
    let listed = text(&sieve(&db, &["admin", "list"]));
    assert!(listed.contains("boss@x.io"), "{listed}");

    let d = sieve::store::Db::open(&db).unwrap();
    let a = d.account_by_email("boss@x.io").unwrap().unwrap();
    assert!(a.admin);
    assert!(sieve::auth::verify_password(a.password_hash.as_deref().unwrap(), "correct-horse-battery"));
    drop(d);

    // An existing password account is promoted; its password stays unless a new one is given.
    let o = sieve_with_input(&db, &["admin", "add", "boss@x.io"], "");
    assert!(o.status.success(), "{}", text(&o));
    let d = sieve::store::Db::open(&db).unwrap();
    assert!(sieve::auth::verify_password(d.account_by_email("boss@x.io").unwrap().unwrap().password_hash.as_deref().unwrap(), "correct-horse-battery"));
    drop(d);

    let o = sieve(&db, &["admin", "remove", "boss@x.io"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&sieve(&db, &["admin", "list"])).contains("boss@x.io"));
    let d = sieve::store::Db::open(&db).unwrap();
    assert!(!d.account_by_email("boss@x.io").unwrap().unwrap().admin, "still an account, no longer admin");
}
