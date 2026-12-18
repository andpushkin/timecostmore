//! The binary must shut down cleanly on SIGTERM (it is PID 1 in Docker), even with an open SSE stream.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn sigterm_exits_cleanly_with_open_sse_stream() {
    let dir = std::env::temp_dir().join(format!("sieve-sig-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = dir.join("sieve.toml");
    std::fs::write(&cfg, format!("listen = \"127.0.0.1:{port}\"\n")).unwrap();
    let _ = std::fs::remove_file(dir.join("t.db"));

    let mut child = Command::new(env!("CARGO_BIN_EXE_sieve"))
        .arg(&cfg)
        .env("SIEVE_DB", dir.join("t.db"))
        .env_remove("ANTHROPIC_API_KEY")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    // Wait until listening.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut sse = loop {
        if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
            break s;
        }
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(50));
    };
    let token = register(port);
    sse.write_all(format!("GET /v1/stream HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n").as_bytes()).unwrap();
    sse.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = [0u8; 64];
    let n = sse.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"), "SSE stream open");

    let started = Instant::now();
    // SAFETY: plain kill(2) on our own child process.
    assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) }, 0);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if started.elapsed() > Duration::from_secs(9) {
            let _ = child.kill();
            panic!("did not exit within 9s of SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "expected clean exit, got {status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Creates an account over plain HTTP/1.1 and returns its session token.
fn register(port: u16) -> String {
    let body = r#"{"email":"sig@x.io","password":"password-123"}"#;
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        c,
        "POST /v1/auth/register HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut resp = String::new();
    c.read_to_string(&mut resp).unwrap();
    let start = resp.find("\"token\":\"").expect("token in register response") + 9;
    resp[start..].split('"').next().unwrap().to_owned()
}
