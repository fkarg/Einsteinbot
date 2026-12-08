use std::net::TcpListener;
use std::process::Command;

#[test]
fn reports_the_endpoint_when_the_tcp_connection_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap();
    drop(listener);

    let output = Command::new(env!("CARGO_BIN_EXE_einsteinbot"))
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &endpoint.port().to_string(),
            "--clients",
            "2",
            "--no-record",
            "--no-tui",
            "--no-target",
        ])
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("cannot establish a TCP connection to {endpoint}")),
        "{stderr}"
    );
    #[cfg(target_os = "macos")]
    {
        assert_eq!(
            stderr.matches("Startup network diagnostics (macOS").count(),
            1,
            "{stderr}"
        );
        assert!(stderr.contains("Bot code-signing identity"), "{stderr}");
        assert!(stderr.contains("Route lookup for 127.0.0.1"), "{stderr}");
        assert!(stderr.contains("TCP comparison using connectx"), "{stderr}");
        assert!(
            stderr.contains("TCP comparison using connect (-O)"),
            "{stderr}"
        );
        assert_eq!(stderr.matches("/usr/bin/nc failed").count(), 2, "{stderr}");
    }
}
