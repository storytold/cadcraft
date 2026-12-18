//! The TLS termination the host puts in front of the cabinet endpoint.
//!
//! A certificate and a private key are files on the host; [`server_config`] reads them once and
//! [`TlsListener`] runs the same HTTP surface as the plain listener over a rustls handshake. The
//! provider is `ring`, so the listener adds no second crypto stack to the build. The adapter keeps
//! no certificate of its own: a host that terminates TLS elsewhere uses [`Listener`](crate::Listener).

use std::fs;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::endpoint::{self, Cabinet, Limits};
use crate::metrics::Counters;

/// Why the TLS listener could not be built or a connection could not be served.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    /// The certificate file could not be read or holds no PEM certificate.
    #[error("certificate {path}: {message}")]
    Certificate {
        /// The certificate file.
        path: PathBuf,
        /// What the reader reported.
        message: String,
    },
    /// The private key file could not be read or holds no PEM private key.
    #[error("private key {path}: {message}")]
    Key {
        /// The key file.
        path: PathBuf,
        /// What the reader reported.
        message: String,
    },
    /// The certificate and the key do not form a server configuration.
    #[error("the certificate and the key do not form a TLS server: {0}")]
    Config(String),
    /// The socket refused to bind or accept.
    #[error("the TLS listener: {0}")]
    Io(#[from] io::Error),
    /// The handshake failed. It is per connection: the listener keeps accepting.
    #[error("the TLS handshake: {0}")]
    Handshake(#[from] rustls::Error),
}

/// Read `certificate` and `key` and build the server configuration once, at startup.
///
/// The certificate file may hold the whole chain, leaf first. The key may be PKCS #8, PKCS #1 or
/// SEC1: the PEM reader picks by its section name.
pub fn server_config(certificate: impl AsRef<Path>, key: impl AsRef<Path>) -> Result<Arc<ServerConfig>, TlsError> {
    let certificate = certificate.as_ref();
    let key = key.as_ref();
    let certificates = read_certificates(certificate)?;
    let key = PrivateKeyDer::from_pem_file(key).map_err(|error| TlsError::Key { path: key.to_owned(), message: error.to_string() })?;
    let config =
        ServerConfig::builder().with_no_client_auth().with_single_cert(certificates, key).map_err(|error| TlsError::Config(error.to_string()))?;
    Ok(Arc::new(config))
}

fn read_certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    let pem = fs::read(path).map_err(|error| TlsError::Certificate { path: path.to_owned(), message: error.to_string() })?;
    let certificates = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| TlsError::Certificate { path: path.to_owned(), message: error.to_string() })?;
    if certificates.is_empty() {
        return Err(TlsError::Certificate { path: path.to_owned(), message: "no PEM certificate in the file".into() });
    }
    Ok(certificates)
}

/// A TLS listener over the cabinet endpoint. `bind` reads the certificate and the key before it
/// listens, so a bad pair fails at startup, not on the first client.
pub struct TlsListener<C: Cabinet> {
    cabinet: Arc<C>,
    listener: TcpListener,
    config: Arc<ServerConfig>,
    counters: Option<Arc<Counters>>,
    limits: Limits,
}

impl<C: Cabinet> TlsListener<C> {
    /// Listen on `addr` with the certificate and key in `certificate` and `key`.
    pub fn bind(cabinet: C, addr: impl ToSocketAddrs, certificate: impl AsRef<Path>, key: impl AsRef<Path>) -> Result<Self, TlsError> {
        Self::metered(cabinet, addr, certificate, key, None, Limits::default())
    }

    /// Listen and count into `counters`, refusing a connection above `limits.max_connections` the
    /// way the plain listener does.
    pub fn metered(
        cabinet: C,
        addr: impl ToSocketAddrs,
        certificate: impl AsRef<Path>,
        key: impl AsRef<Path>,
        counters: Option<Arc<Counters>>,
        limits: Limits,
    ) -> Result<Self, TlsError> {
        let config = server_config(certificate, key)?;
        let listener = TcpListener::bind(addr)?;
        Ok(TlsListener { cabinet: Arc::new(cabinet), listener, config, counters, limits })
    }

    /// The address the host reached: the port is resolved when it was `0`.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Accept and answer one connection, handshake included, then return.
    pub fn accept_once(&self) -> Result<(), TlsError> {
        let (stream, _) = self.listener.accept()?;
        self.serve(stream)
    }

    /// Hand the accepted socket to the endpoint over a server-side TLS stream.
    pub fn serve(&self, stream: TcpStream) -> Result<(), TlsError> {
        match &self.counters {
            Some(counters) => {
                if counters.live_peers() >= self.limits.max_connections as u64 {
                    counters.connection_refused();
                    return self.refuse(stream);
                }
                let _peer = counters.peer();
                self.handshake(stream, Some(counters.as_ref()))
            }
            None => self.handshake(stream, None),
        }
    }

    fn handshake(&self, stream: TcpStream, counters: Option<&Counters>) -> Result<(), TlsError> {
        let connection = ServerConnection::new(Arc::clone(&self.config))?;
        let mut stream = StreamOwned::new(connection, stream);
        endpoint::serve_metered(self.cabinet.as_ref(), &mut stream, counters)?;
        // The response is written; the close_notify tells the client the stream ended on purpose
        // rather than by a dropped socket.
        stream.conn.send_close_notify();
        stream.flush()?;
        Ok(())
    }

    /// Answer a connection refused at the limit, then close it.
    fn refuse(&self, stream: TcpStream) -> Result<(), TlsError> {
        let connection = ServerConnection::new(Arc::clone(&self.config))?;
        let mut stream = StreamOwned::new(connection, stream);
        endpoint::refuse_over_limit(&mut stream)?;
        stream.conn.send_close_notify();
        stream.flush()?;
        Ok(())
    }

    /// Answer connections until the process stops. A refused handshake is not fatal.
    pub fn run(&self) {
        loop {
            let _ = self.accept_once();
        }
    }
}
