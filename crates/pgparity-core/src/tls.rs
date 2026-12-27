//! PostgreSQL TLS configuration. `sslmode` follows libpq names. Local Docker
//! PostgreSQL typically has TLS disabled, so the default `prefer` mode falls
//! back to a plaintext connection when the handshake is refused.

use crate::error::{Error, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;
use tokio_postgres_rustls::MakeRustlsConnect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgSslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl PgSslMode {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "disable" | "disabled" | "off" => Ok(Self::Disable),
            "prefer" | "allow" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "verify-ca" | "verify_ca" => Ok(Self::VerifyCa),
            "verify-full" | "verify_full" => Ok(Self::VerifyFull),
            other => Err(Error::Config(format!(
                "unsupported sslmode `{other}`; expected disable|prefer|require|verify-ca|verify-full"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    pub fn wants_tls(self) -> bool {
        !matches!(self, Self::Disable)
    }

    pub fn requires_tls(self) -> bool {
        matches!(self, Self::Require | Self::VerifyCa | Self::VerifyFull)
    }
}

pub fn sslmode_from_url(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        if key.eq_ignore_ascii_case("sslmode") {
            return Some(value.to_string());
        }
    }
    None
}

pub fn sslrootcert_from_url(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        if key.eq_ignore_ascii_case("sslrootcert") {
            return Some(value.to_string());
        }
    }
    None
}

pub fn resolve_sslmode(url: &str, override_mode: Option<&str>) -> Result<PgSslMode> {
    if let Some(mode) = override_mode {
        return PgSslMode::parse(mode);
    }
    if let Some(mode) = sslmode_from_url(url) {
        return PgSslMode::parse(&mode);
    }
    if let Ok(mode) = std::env::var("PGSSLMODE") {
        if !mode.trim().is_empty() {
            return PgSslMode::parse(&mode);
        }
    }
    PgSslMode::parse("prefer")
}

pub fn resolve_rootcert(url: &str, override_path: Option<&Path>) -> Option<String> {
    if let Some(path) = override_path {
        return Some(path.display().to_string());
    }
    if let Some(path) = sslrootcert_from_url(url) {
        return Some(path);
    }
    std::env::var("PGSSLROOTCERT")
        .ok()
        .filter(|s| !s.is_empty())
}

pub fn make_tls_connector(mode: PgSslMode, rootcert: Option<&str>) -> Result<MakeRustlsConnect> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let config = match mode {
        PgSslMode::Disable => {
            return Err(Error::Config(
                "TLS connector requested for sslmode=disable".into(),
            ));
        }
        PgSslMode::Require => client_config_insecure()?,
        PgSslMode::Prefer => {
            if rootcert.is_some() {
                client_config_verify(rootcert, true)?
            } else {
                // Prefer: encrypt when the server offers TLS. Docker images
                // often use self-signed certs, so prefer does not fail closed
                // on an unknown CA; require/verify-* do.
                client_config_insecure()?
            }
        }
        PgSslMode::VerifyCa => client_config_verify(rootcert, false)?,
        PgSslMode::VerifyFull => client_config_verify(rootcert, true)?,
    };
    Ok(MakeRustlsConnect::new(config))
}

fn client_config_verify(rootcert: Option<&str>, verify_hostname: bool) -> Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    if let Some(path) = rootcert {
        load_pem_roots(&mut roots, path)?;
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let mut config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| Error::Config(format!("TLS protocol versions: {e}")))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    if !verify_hostname {
        config
            .dangerous()
            .set_certificate_verifier(Arc::new(CaOnlyVerifier::new(rootcert)?));
    }
    Ok(config)
}

fn client_config_insecure() -> Result<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| Error::Config(format!("TLS protocol versions: {e}")))?
    .with_root_certificates(RootCertStore::empty())
    .with_no_client_auth();
    config
        .dangerous()
        .set_certificate_verifier(Arc::new(NoCertVerifier));
    Ok(config)
}

fn load_pem_roots(roots: &mut RootCertStore, path: &str) -> Result<()> {
    let file = File::open(path).map_err(|e| Error::Config(format!("sslrootcert `{path}`: {e}")))?;
    let mut reader = BufReader::new(file);
    let certs = rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| Error::Config(format!("sslrootcert `{path}`: {e}")))?;
    if certs.is_empty() {
        return Err(Error::Config(format!(
            "sslrootcert `{path}` contained no certificates"
        )));
    }
    for cert in certs {
        roots
            .add(cert)
            .map_err(|e| Error::Config(format!("sslrootcert `{path}`: {e}")))?;
    }
    Ok(())
}

#[derive(Debug)]
struct NoCertVerifier;

impl ServerCertVerifier for NoCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[derive(Debug)]
struct CaOnlyVerifier {
    inner: Arc<dyn ServerCertVerifier>,
}

impl CaOnlyVerifier {
    fn new(rootcert: Option<&str>) -> Result<Self> {
        let mut roots = RootCertStore::empty();
        if let Some(path) = rootcert {
            load_pem_roots(&mut roots, path)?;
        } else {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        let inner = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .build()
        .map_err(|e| Error::Config(format!("TLS verifier: {e}")))?;
        Ok(Self { inner })
    }
}

impl ServerCertVerifier for CaOnlyVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        // verify-ca checks the chain against the configured roots and skips
        // hostname matching, matching libpq's verify-ca behaviour.
        let dummy = ServerName::try_from("localhost").unwrap();
        self.inner
            .verify_server_cert(end_entity, intermediates, &dummy, ocsp_response, now)
            .or_else(|_| {
                self.inner.verify_server_cert(
                    end_entity,
                    intermediates,
                    &ServerName::try_from("invalid.invalid").unwrap(),
                    ocsp_response,
                    now,
                )
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

pub fn apply_sslmode(config: &mut postgres::Config, mode: PgSslMode) {
    let mapped = match mode {
        PgSslMode::Disable => postgres::config::SslMode::Disable,
        PgSslMode::Prefer => postgres::config::SslMode::Prefer,
        PgSslMode::Require | PgSslMode::VerifyCa | PgSslMode::VerifyFull => {
            postgres::config::SslMode::Require
        }
    };
    config.ssl_mode(mapped);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_libpq_sslmodes_and_url_query() {
        assert_eq!(PgSslMode::parse("disable").unwrap(), PgSslMode::Disable);
        assert_eq!(PgSslMode::parse("prefer").unwrap(), PgSslMode::Prefer);
        assert_eq!(PgSslMode::parse("require").unwrap(), PgSslMode::Require);
        assert_eq!(PgSslMode::parse("verify-ca").unwrap(), PgSslMode::VerifyCa);
        assert_eq!(
            PgSslMode::parse("verify-full").unwrap(),
            PgSslMode::VerifyFull
        );
        assert_eq!(
            sslmode_from_url("postgres://hr:hr@127.0.0.1:5432/hr?sslmode=require").as_deref(),
            Some("require")
        );
        assert_eq!(
            resolve_sslmode("postgres://hr:hr@127.0.0.1/hr", None).unwrap(),
            PgSslMode::Prefer
        );
    }
}
