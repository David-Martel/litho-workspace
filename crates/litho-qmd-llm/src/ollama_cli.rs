//! Bounded access to the `ollama` command line.
//!
//! On Windows every `ollama` client command starts the Ollama app when no server is
//! listening. The app inherits the client's stdout pipe and outlives it, so
//! `Command::output()`, which reads until the pipe closes, blocks for as long as the app
//! runs. `litho-qmd-mcp` hit that before it read its first message, and MCP clients gave up
//! after 30 s. Two rules prevent it: do not call the CLI unless a server is already
//! listening, and put the deadline on the pipe read as well as on the process.

use litho_qmd_core::{QmdError, QmdResult};
use std::env;
use std::ffi::OsString;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_PORT: u16 = 11434;
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const LIST_DEADLINE: Duration = Duration::from_secs(5);
/// Generous, because the first `run` after a pause loads the model.
const RUN_DEADLINE: Duration = Duration::from_secs(120);

/// How to reach Ollama: the CLI program and the server address the CLI will use.
#[derive(Debug, Clone)]
pub(crate) struct OllamaCli {
    program: OsString,
    server: (String, u16),
}

impl OllamaCli {
    pub(crate) fn from_env() -> Self {
        let host = env::var("OLLAMA_HOST").unwrap_or_default();
        Self::new("ollama", parse_server(&host))
    }

    pub(crate) fn new(program: impl Into<OsString>, server: (String, u16)) -> Self {
        Self {
            program: program.into(),
            server,
        }
    }

    pub(crate) fn list_models(&self) -> QmdResult<Vec<String>> {
        let text = self.call(&["list"], LIST_DEADLINE)?;
        Ok(text
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_string)
            .collect())
    }

    pub(crate) fn generate(&self, model: &str, prompt: &str) -> QmdResult<String> {
        self.call(&["run", model, prompt], RUN_DEADLINE)
    }

    fn call(&self, args: &[&str], deadline: Duration) -> QmdResult<String> {
        if !self.server_is_listening() {
            return Err(QmdError::Internal(format!(
                "no ollama server is listening on {}:{}",
                self.server.0, self.server.1
            )));
        }
        let mut command = Command::new(&self.program);
        command.args(args);
        output_within(command, deadline)
    }

    fn server_is_listening(&self) -> bool {
        (self.server.0.as_str(), self.server.1)
            .to_socket_addrs()
            .is_ok_and(|mut addrs| {
                addrs.any(|addr| TcpStream::connect_timeout(&addr, PROBE_TIMEOUT).is_ok())
            })
    }
}

/// Reads `OLLAMA_HOST` the way the CLI does: optional scheme and path, optional port, and a
/// wildcard bind address meaning "this machine".
fn parse_server(raw: &str) -> (String, u16) {
    let raw = raw.trim();
    let (scheme_port, rest) = match raw.split_once("://") {
        Some(("https", rest)) => (443, rest),
        Some(("http", rest)) => (80, rest),
        Some((_, rest)) => (DEFAULT_PORT, rest),
        None => (DEFAULT_PORT, raw),
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) = match authority.strip_prefix('[').and_then(|v| v.split_once(']')) {
        Some((v6, tail)) => (v6, tail.strip_prefix(':')),
        None => match authority.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            _ => (authority, None),
        },
    };
    let host = match host {
        "" | "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        other => other,
    };
    let port = port.and_then(|p| p.parse().ok()).unwrap_or(scheme_port);
    (host.to_string(), port)
}

/// Runs `command` and returns its stdout, or an error once `deadline` has passed. The reader
/// threads are left behind on a timeout: a process that inherited the pipe may hold it open
/// for hours, and they end when it closes.
fn output_within(mut command: Command, deadline: Duration) -> QmdResult<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let give_up_at = Instant::now() + deadline;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| QmdError::Internal(format!("failed to start {name}: {e}")))?;

    let stdout = read_in_background(child.stdout.take());
    let stderr = read_in_background(child.stderr.take());
    let remaining = || give_up_at.saturating_duration_since(Instant::now());
    let (Ok(stdout), Ok(stderr)) = (
        stdout.recv_timeout(remaining()),
        stderr.recv_timeout(remaining()),
    ) else {
        // Already exited when only an inherited pipe is still open; both calls are then no-ops.
        let _ = child.kill();
        let _ = child.wait();
        return Err(QmdError::Internal(format!(
            "{name} did not finish within {} ms",
            deadline.as_millis()
        )));
    };

    let status = child
        .wait()
        .map_err(|e| QmdError::Internal(format!("failed to wait for {name}: {e}")))?;
    if !status.success() {
        return Err(QmdError::Internal(format!(
            "{name} failed ({:?}): {}",
            status.code(),
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn read_in_background(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLE: &str = "QMD_TEST_OLLAMA_ROLE";

    /// This test binary, re-run as a stand-in for the `ollama` client.
    fn stand_in(role: &str) -> Command {
        let mut command = Command::new(env::current_exe().expect("test binary path"));
        command
            .args([
                "--exact",
                "ollama_cli::tests::stand_in_process",
                "--nocapture",
            ])
            .env(ROLE, role);
        command
    }

    /// Not a check of its own: the body of the stand-in processes. A normal run has no role
    /// and returns at once.
    #[test]
    fn stand_in_process() {
        match env::var(ROLE).as_deref() {
            Ok("quick") => println!("stand-in output"),
            // The Ollama app: outlives its parent and holds the inherited pipes.
            Ok("app") => thread::sleep(Duration::from_secs(8)),
            // The client that starts the app and exits.
            Ok("starts-app") => {
                #[allow(clippy::zombie_processes, reason = "outliving the parent is the point")]
                stand_in("app").spawn().expect("spawn stand-in app");
            }
            _ => {}
        }
    }

    /// Why: the MCP server hung at start-up because the client exited but the app it had
    /// started kept stdout open. The deadline must cover the read, not only the process.
    #[test]
    fn a_grandchild_holding_the_pipe_cannot_block_past_the_deadline() {
        let started = Instant::now();
        let result = output_within(stand_in("starts-app"), Duration::from_secs(1));
        assert!(result.is_err(), "the pipe never closed: {result:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "returned only after {:?}",
            started.elapsed()
        );
    }

    /// Why: positive control for the deadline test; the same stand-in must succeed when
    /// nothing holds the pipe.
    #[test]
    fn output_of_a_command_that_finishes_is_returned() {
        let text = output_within(stand_in("quick"), Duration::from_secs(20)).expect("output");
        assert!(text.contains("stand-in output"), "{text}");
    }

    /// Why: probing the wrong address would report a running server as absent and silently
    /// turn model use off for anyone who sets `OLLAMA_HOST`.
    #[test]
    fn ollama_host_forms_resolve_to_the_address_the_cli_uses() {
        for (raw, host, port) in [
            ("", "127.0.0.1", 11434),
            ("0.0.0.0", "127.0.0.1", 11434),
            ("0.0.0.0:9000", "127.0.0.1", 9000),
            ("gpu-box", "gpu-box", 11434),
            ("http://gpu-box:8080/", "gpu-box", 8080),
            ("http://gpu-box", "gpu-box", 80),
            ("https://gpu-box/ollama", "gpu-box", 443),
            ("[::1]:9000", "::1", 9000),
            ("[::]", "::1", 11434),
        ] {
            assert_eq!(parse_server(raw), (host.to_string(), port), "{raw:?}");
        }
    }
}
