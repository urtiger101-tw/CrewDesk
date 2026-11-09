//! Pin verification still verifies the handshake signature with ring.
use super::super::{devices::decode_hex, proto::fingerprint};
use anyhow::{Result, bail};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};
use std::sync::Mutex;
use subtle::ConstantTimeEq;

#[derive(Debug)]
pub struct PinVerifier {
    pin: Option<[u8; 32]>,
    observed: Mutex<Option<String>>,
}

pub fn parse_fingerprint(value: &str) -> Result<[u8; 32]> {
    let Some(bytes) = value.strip_prefix("sha256:").and_then(decode_hex::<32>) else {
        bail!("fingerprint must be sha256: followed by 64 lowercase hex digits");
    };
    Ok(bytes)
}

impl PinVerifier {
    pub fn new(pin: Option<&str>) -> Result<Self> {
        Ok(Self {
            pin: pin.map(parse_fingerprint).transpose()?,
            observed: Mutex::new(None),
        })
    }
    pub fn observed(&self) -> Option<String> {
        self.observed.lock().ok()?.clone()
    }
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        use sha2::{Digest, Sha256};
        let digest: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if self
            .pin
            .as_ref()
            .is_some_and(|pin| !bool::from(pin.ct_eq(&digest)))
        {
            return Err(Error::General("hub fingerprint changed; possible man-in-the-middle attack; if reinstalled, use machine remove ID, then machine add lan://HOST:PORT with the confirmed --fingerprint to pair again".into()));
        }
        *self
            .observed
            .lock()
            .map_err(|_| Error::General("pin verifier unavailable".into()))? =
            Some(fingerprint(end_entity.as_ref()));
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
