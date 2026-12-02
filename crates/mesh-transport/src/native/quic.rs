//! QUIC, behind the same boundary as WebRTC.
//!
//! One endpoint listens and dials. Certificates are self-signed. The
//! fingerprint is the SHA-256 of the certificate DER and is pinned from
//! signalling. ALPN is `mesh/1`. The handshake signature is still checked.

use std::net::SocketAddr;
use std::sync::{Arc, Once};
use std::time::Duration;

use anyhow::{anyhow, Context};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::frame::{self, FrameReader};
use mesh_core::wire::MAX_RECV;

const ALPN: &[u8] = b"mesh/1";

pub struct Identity {
    pub fingerprint: [u8; 32],
    pub endpoint: quinn::Endpoint,
    /// Address placed in the offer. `0.0.0.0:port` is rewritten by the hub
    /// to the observed TCP address.
    pub advertise: SocketAddr,
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
}

impl Identity {
    /// A client config that pins the offerer's certificate and presents ours.
    pub fn client(&self, expected: [u8; 32]) -> anyhow::Result<quinn::ClientConfig> {
        client_config(
            vec![CertificateDer::from(self.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone())),
            expected,
        )
    }
}

pub fn identity() -> anyhow::Result<Identity> {
    install_ring();
    let key = rcgen::KeyPair::generate().context("mesh key")?;
    let params = rcgen::CertificateParams::new(vec!["mesh".into()]).context("mesh cert params")?;
    let cert = params.self_signed(&key).context("mesh cert")?;
    let der = cert.der().to_vec();
    let fingerprint = sha256(&der);
    let key_bytes = key.serialize_der();
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_bytes.clone()));
    let server_crypto = rustls_server(vec![CertificateDer::from(der.clone())], key_der)?;
    let server = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(server_crypto)
            .map_err(|e| anyhow!("quic server crypto: {e}"))?,
    ));
    let endpoint = quinn::Endpoint::server(server, SocketAddr::from(([0, 0, 0, 0], 0)))
        .context("quic bind")?;
    let bound = endpoint.local_addr().context("quic addr")?;
    let advertise = SocketAddr::from(([0, 0, 0, 0], bound.port()));
    Ok(Identity {
        fingerprint,
        endpoint,
        advertise,
        cert_der: der,
        key_der: key_bytes,
    })
}

pub fn client_config(
    cert_chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    expected: [u8; 32],
) -> anyhow::Result<quinn::ClientConfig> {
    install_ring();
    let mut crypto =
        rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinServer {
                provider: provider(),
                expected: Some(expected),
                hints: Vec::new(),
            }))
            .with_client_auth_cert(cert_chain, key)
            .map_err(|e| anyhow!("client auth: {e}"))?;
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    let mut client = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(crypto)
            .map_err(|e| anyhow!("quic client crypto: {e}"))?,
    ));
    client.transport_config(Arc::new(transport()));
    Ok(client)
}

pub fn peer_fingerprint(conn: &quinn::Connection) -> Option<[u8; 32]> {
    let id = conn.peer_identity()?;
    let certs = id.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    let first = certs.first()?;
    Some(sha256(first.as_ref()))
}

/// Frame the stream. `tx` carries one payload at a time. A bad length ends the task.
pub fn spawn_stream(
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    link: u64,
    frames: mpsc::UnboundedSender<(u64, Result<Vec<u8>, ()>)>,
) -> mpsc::Sender<Vec<u8>> {
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(1);
    tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if send.write_all(&frame).await.is_err() {
                break;
            }
        }
        let _ = send.finish();
    });
    tokio::spawn(async move {
        let mut reader = FrameReader::new(MAX_RECV);
        let mut buf = [0u8; 16 * 1024];
        loop {
            match recv.read(&mut buf).await {
                Ok(Some(n)) if n > 0 => match reader.push(&buf[..n]) {
                    Ok(msgs) => {
                        for m in msgs {
                            if frames.send((link, Ok(m))).is_err() {
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        let _ = frames.send((link, Err(())));
                        return;
                    }
                },
                _ => {
                    let _ = frames.send((link, Err(())));
                    return;
                }
            }
        }
    });
    tx
}

pub fn encode(payload: &[u8]) -> Vec<u8> {
    frame::encode(payload)
}

fn install_ring() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(bytes));
    out
}

fn transport() -> quinn::TransportConfig {
    let mut t = quinn::TransportConfig::default();
    t.max_idle_timeout(Some(Duration::from_secs(10).try_into().expect("idle")));
    t.keep_alive_interval(Some(Duration::from_secs(2)));
    t.max_concurrent_uni_streams(quinn::VarInt::from_u32(0));
    t.max_concurrent_bidi_streams(quinn::VarInt::from_u32(8));
    t
}

fn rustls_server(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> anyhow::Result<rustls::ServerConfig> {
    let verifier = Arc::new(AcceptClient {
        provider: provider(),
        hints: Vec::new(),
    });
    let mut crypto =
        rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain, key)
            .map_err(|e| anyhow!("server cert: {e}"))?;
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    Ok(crypto)
}

/// Accept any client certificate. The signature is still verified. The
/// fingerprint is compared after the handshake, once the answer is known.
#[derive(Debug)]
struct AcceptClient {
    provider: Arc<CryptoProvider>,
    hints: Vec<DistinguishedName>,
}

impl ClientCertVerifier for AcceptClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &self.hints
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Answerer: the offer already carried the server fingerprint.
#[derive(Debug)]
struct PinServer {
    provider: Arc<CryptoProvider>,
    expected: Option<[u8; 32]>,
    hints: Vec<DistinguishedName>,
}

impl ServerCertVerifier for PinServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if let Some(expected) = self.expected {
            if sha256(end_entity.as_ref()) != expected {
                return Err(Error::General("fingerprint mismatch".into()));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        Some(&self.hints)
    }
}
