use super::{PostgresQmdStore, RuntimeDbSettings, SslMode, parse_postgres_config};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

// Protects: a URL must not silently weaken an explicit PostgreSQL TLS requirement.
// Detects: unknown, empty or repeated sslmode falling through to a client default.
// Needs: synthetic PostgreSQL URLs, no network.
// Breadcrumb: crates/litho-qmd-storage/src/lib.rs, parse_postgres_config
#[test]
fn sslmode_is_explicit_and_unambiguous() {
    let parse =
        |options: &str| parse_postgres_config(&format!("postgres://localhost/db?{options}"));
    assert_eq!(
        parse("SSLmode=Require").unwrap().get_ssl_mode(),
        SslMode::Require
    );
    for invalid in [
        "sslmode=verify-full",
        "sslmode=",
        "sslmode=require&SSLMODE=disable",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}

// Capture exactly the first connection. A server declining TLS must never see
// a startup packet from a client requiring encryption.
fn first_packet(mode: &str, bootstrap: bool) -> std::io::Result<([u8; 8], usize)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!(
        "postgresql://test:fixture@{}/index?sslmode={mode}",
        listener.local_addr()?
    );
    listener.set_nonblocking(true)?;
    let server = std::thread::spawn(move || -> std::io::Result<_> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        };

        drop(listener);
        // Windows inherits nonblocking mode from the listener.
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut packet = [0; 8];
        socket.read_exact(&mut packet)?;
        let after = if packet == SSL_REQUEST {
            socket.write_all(b"N")?;
            socket.read(&mut [0; 1])?
        } else {
            0
        };
        Ok((packet, after))
    });
    let settings = RuntimeDbSettings {
        database_url: url.clone(),
        admin_db: "postgres".into(),
        bootstrap,
        pool_max: 4,
        pool_min_idle: 0,
        pool_connect_timeout_ms: 1000,
        pool_idle_timeout_ms: 5000,
        pool_max_lifetime_ms: 10000,
        pool_test_on_check_out: false,
        db_connect_timeout_ms: 1000,
        allow_tls: true,
        allow_insecure_tls: false,
    };
    let dir = tempfile::tempdir()?;
    assert!(PostgresQmdStore::open_with_runtime(url, dir.path().join("config"), settings).is_err());
    server
        .join()
        .map_err(|_| std::io::Error::other("PostgreSQL test listener panicked"))?
}

const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 4, 210, 22, 47];

// Protects: runtime and bootstrap negotiate TLS before sending PostgreSQL startup data.
// Detects: plaintext probes or a downgrade when a server refuses transport security.
// Needs: a loopback listener that answers N, with Disable and Prefer as controls.
// Breadcrumb: crates/litho-qmd-storage/src/lib.rs, PostgresQmdStore::open_with_runtime
#[test]
fn tls_requirement_reaches_the_wire() -> std::io::Result<()> {
    for bootstrap in [false, true] {
        assert_eq!(first_packet("require", bootstrap)?, (SSL_REQUEST, 0));
    }
    assert_eq!(&first_packet("disable", false)?.0[4..], &[0, 3, 0, 0]);
    assert_eq!(first_packet("prefer", false)?, (SSL_REQUEST, 1));
    Ok(())
}

// Protects: contradictory TLS flags fail before bootstrap and connection pooling.
// Detects: silently weakening Require or offering insecure TLS when TLS is disabled.
// Needs: PostgreSQL configuration objects only, no sockets or credentials.
// Breadcrumb: crates/litho-qmd-storage/src/lib.rs, postgres_transport
#[test]
fn reject_conflicting_transport_flags() {
    use super::postgres_transport;
    let mut config = parse_postgres_config("host=localhost sslmode=require").unwrap();
    assert!(postgres_transport(&mut config, false, false).is_err());
    assert!(postgres_transport(&mut config, true, true).is_err());
    assert!(
        postgres_transport(&mut config, true, false)
            .unwrap()
            .is_some()
    );
    assert_eq!(config.get_ssl_mode(), SslMode::Require);
    config.ssl_mode(SslMode::Disable);
    assert!(postgres_transport(&mut config, true, true).is_err());
    assert!(
        postgres_transport(&mut config, true, false)
            .unwrap()
            .is_none()
    );
    config.ssl_mode(SslMode::Prefer);
    assert!(postgres_transport(&mut config, false, true).is_err());
    assert!(
        postgres_transport(&mut config, false, false)
            .unwrap()
            .is_none()
    );
    assert_eq!(config.get_ssl_mode(), SslMode::Disable);
}
