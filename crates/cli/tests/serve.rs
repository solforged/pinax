//! Runs `pinax serve` and talks to it over real connections, as a browser does.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

struct Server {
    process: Child,
    address: SocketAddr,
    /// Kept open, since the server goes on to say more and stops when nobody can hear it.
    _output: BufReader<ChildStdout>,
}

impl Server {
    fn start() -> Self {
        let address = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_pinax"))
            .args(["--library", concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/library")])
            .args(["serve", "--bind", &address.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(process.stdout.take().unwrap());
        let mut said = String::new();
        output.read_line(&mut said).unwrap();
        assert!(said.contains("listening"), "{said}");
        Self { process, address, _output: output }
    }

    /// Asks for something on a connection that then stays open.
    fn ask(&self) -> TcpStream {
        let mut connection = TcpStream::connect(self.address).unwrap();
        connection.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        connection.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        connection
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn is_answered(mut connection: &TcpStream) -> bool {
    connection.read(&mut [0; 1024]).is_ok_and(|len| len > 0)
}

/// Browsers open six connections at once and keep them, so one that has to wait for another to
/// close leaves a page blank for minutes.
#[test]
fn connections_opened_together_are_all_answered() {
    let server = Server::start();
    // By the time this is answered, the server's threads are waiting for more.
    assert!(is_answered(&server.ask()));

    let connections: Vec<TcpStream> = (0..6).map(|_| server.ask()).collect();
    let unanswered = connections.iter().filter(|connection| !is_answered(connection)).count();
    assert_eq!(unanswered, 0);
}
