use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub(super) fn open(host: &str, port: u16) -> Result<TcpStream, Failure> {
    let started = Instant::now();
    TcpStream::connect((host, port)).map_err(|source| Failure {
        host: host.to_owned(),
        port,
        elapsed: started.elapsed(),
        source,
    })
}

#[derive(Debug)]
pub(super) struct Failure {
    host: String,
    port: u16,
    elapsed: Duration,
    source: io::Error,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let endpoint = self.host.parse::<IpAddr>().map_or_else(
            |_| format!("{}:{}", self.host, self.port),
            |ip| SocketAddr::new(ip, self.port).to_string(),
        );
        write!(
            f,
            "cannot establish a TCP connection to {endpoint}: {} (connect took {:.1} ms)",
            self.source,
            self.elapsed.as_secs_f64() * 1_000.0
        )
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

#[cfg(target_os = "macos")]
impl Failure {
    pub(super) fn print_diagnostics(&self) {
        eprintln!(
            "Startup network diagnostics (macOS, bot PID {})",
            std::process::id()
        );
        print_command("macOS version and build", "/usr/bin/sw_vers", &[]);
        if let Ok(executable) = std::env::current_exe()
            && let Some(path) = executable.to_str()
        {
            print_command(
                "Bot code-signing identity",
                "/usr/bin/codesign",
                &["-dv", "--verbose=3", path],
            );
        }
        if self.source.kind() == io::ErrorKind::HostUnreachable {
            eprintln!("  macOS can return this error when network policy blocks a process.");
        }

        // A numeric destination lets the comparison target the exact address without a new lookup.
        let Ok(ip) = self.host.parse::<IpAddr>() else {
            eprintln!("  Route and nc checks skipped because the destination is a hostname.");
            return;
        };
        let family = if ip.is_ipv4() { "-inet" } else { "-inet6" };
        let address = ip.to_string();
        if let Some(route) = print_command(
            &format!("Route lookup for {ip}"),
            "/sbin/route",
            &["-n", "get", family, &address],
        ) && ip.is_ipv4()
            && let Some(interface) = String::from_utf8_lossy(&route.stdout)
                .lines()
                .find_map(|line| line.trim().strip_prefix("interface:"))
        {
            let interface = interface.trim();
            print_command(
                &format!("IPv4 address assigned to {interface}"),
                "/usr/sbin/ipconfig",
                &["getifaddr", interface],
            );
        }

        // Apple's nc defaults to connectx. -O runs the same tool with plain connect.
        let port = self.port.to_string();
        print_command(
            "TCP comparison using connectx (3 s timeout)",
            "/usr/bin/nc",
            &["-nvz", "-G", "3", &address, &port],
        );
        print_command(
            "TCP comparison using connect (-O) (3 s timeout)",
            "/usr/bin/nc",
            &["-O", "-nvz", "-G", "3", &address, &port],
        );
    }
}

#[cfg(target_os = "macos")]
fn print_command(label: &str, path: &str, args: &[&str]) -> Option<std::process::Output> {
    match std::process::Command::new(path).args(args).output() {
        Ok(output) => {
            if output.status.success() {
                eprintln!("  {label} ({path} succeeded)");
            } else {
                eprintln!("  {label} ({path} failed with {})", output.status);
            }
            for bytes in [&output.stdout, &output.stderr] {
                for line in String::from_utf8_lossy(bytes).lines() {
                    eprintln!("    {}", line.trim());
                }
            }
            Some(output)
        }
        Err(error) => {
            eprintln!("  {label} (could not run {path}: {error})");
            None
        }
    }
}
