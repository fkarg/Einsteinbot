use std::io::{self, Read};
use std::net::TcpStream;
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::time::Duration;

pub(super) struct TargetWake(UnixStream);

impl TargetWake {
    pub(super) fn pair() -> io::Result<(Self, UnixStream)> {
        let (wake, notify) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        notify.set_nonblocking(true)?;
        Ok((Self(wake), notify))
    }

    /// Wait for inbound data, worker completion, or the session's next timer check.
    /// The caller applies TCP input before considering a worker result.
    pub(super) fn wait(&mut self, stream: &TcpStream, timeout: Duration) -> io::Result<bool> {
        let mut fds = [
            libc::pollfd {
                fd: stream.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: the array has two initialized entries and both descriptors are borrowed.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout.as_millis() as _) } < 0 {
            return Err(io::Error::last_os_error());
        }
        if fds[1].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return Err(io::Error::other("target worker notification closed"));
        }
        if fds[1].revents & libc::POLLIN != 0 {
            let mut signals = [0; 32];
            loop {
                match self.0.read(&mut signals) {
                    Ok(0) => return Err(io::Error::other("target worker notification closed")),
                    Ok(_) => continue,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(fds[0].revents != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn result_wakes_a_quiet_connection_and_does_not_hide_tcp_input() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let (mut wake, mut notify) = TargetWake::pair().unwrap();
        assert!(!wake.wait(&stream, Duration::ZERO).unwrap());
        notify.write_all(&[1, 1]).unwrap();
        assert!(!wake.wait(&stream, Duration::from_secs(1)).unwrap());
        let mut signal = [0];
        assert_eq!(
            wake.0.read(&mut signal).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );

        peer.write_all(&[7]).unwrap();
        // Wait until the data is readable. A successful peer write alone only means
        // the peer's send buffer accepted the bytes.
        assert!(wake.wait(&stream, Duration::from_secs(1)).unwrap());
        notify.write_all(&[1]).unwrap();
        assert!(wake.wait(&stream, Duration::from_secs(1)).unwrap());
        stream.read_exact(&mut signal).unwrap();
        assert_eq!(signal, [7]);
        drop(notify);
        assert!(wake.wait(&stream, Duration::from_secs(1)).is_err());
    }
}
