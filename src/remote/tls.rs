//! TLS for FTP and WebDAV. Certificates are checked as the system does it. One it doesn't trust is let through only when
//! it's the very one a person said yes to for this server.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};

use super::{Site, Trouble, lock, unpin};
use crate::i18n::tr;

/// What there's to say about the certificate the server showed last.
#[derive(Debug, Default)]
pub struct Shown {
    pub wrong: Mutex<Option<Trouble>>,
    /// the system trusts it
    proper: AtomicBool,
}

impl Shown {
    /// The connection worked, so the certificate is the server's own: anybody can show it, but not sign with its key. When
    /// it's a proper one, the one that was accepted before would only be there for whoever got hold of that one's key.
    pub fn settle(&self, site: &Site) {
        if self.proper.load(Ordering::SeqCst) {
            unpin(site);
        }
    }
}

#[derive(Debug)]
struct Check {
    system: Arc<dyn ServerCertVerifier>,
    pin: Option<String>,
    found: Arc<Shown>,
}

/// The SHA-256 of a certificate, as browsers write it.
fn print_of(cert: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

fn why(e: &Error) -> String {
    match e {
        Error::InvalidCertificate(CertificateError::Expired | CertificateError::ExpiredContext { .. }) => tr("it has expired").into(),
        Error::InvalidCertificate(CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }) => tr("it's for a server of another name").into(),
        Error::InvalidCertificate(CertificateError::Revoked) => tr("it has been withdrawn").into(),
        // the last is what a server that made its own comes out as, with whatever words the system has for it
        Error::InvalidCertificate(CertificateError::UnknownIssuer | CertificateError::Other(_)) => tr("nobody this PC trusts vouches for it").into(),
        e => e.to_string(),
    }
}

/// What's to be said about a certificate nobody vouches for: nothing when it's the one that was accepted.
fn judge(pin: Option<&str>, print: String, why: String) -> Option<Trouble> {
    (pin != Some(print.as_str())).then(|| Trouble::Certificate { print, why, other: pin.is_some() })
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, others: &[CertificateDer<'_>], name: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
        let trusted = self.system.verify_server_cert(cert, others, name, ocsp, now);
        self.found.proper.store(trusted.is_ok(), Ordering::SeqCst);
        trusted.or_else(|e| {
            match judge(self.pin.as_deref(), print_of(cert), why(&e)) {
                None => Ok(ServerCertVerified::assertion()),
                t => {
                    *lock(&self.found.wrong) = t;
                    Err(e)
                }
            }
        })
    }

    // that the server really has the certificate's key is checked for a pinned one too
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.system.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.system.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.system.supported_verify_schemes()
    }
}

static OLDER: [&rustls::SupportedProtocolVersion; 1] = [&rustls::version::TLS12];

/// How to talk TLS to a server, and where to look for what was wrong with its certificate. `one_session`: only TLS 1.2,
/// whose sessions can be gone on with any number of times. FTP servers want that for every file, and TLS 1.3 gives only
/// a few tickets for it, which run out.
pub fn config(pin: Option<String>, one_session: bool) -> io::Result<(ClientConfig, Arc<Shown>)> {
    let wrong = |e: Error| io::Error::other(e.to_string());
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let found = Arc::<Shown>::default();
    let check = Check { system: Arc::new(rustls_platform_verifier::Verifier::new(crypto.clone()).map_err(wrong)?), pin, found: found.clone() };
    let config = ClientConfig::builder_with_provider(crypto)
        .with_protocol_versions(if one_session { &OLDER } else { rustls::DEFAULT_VERSIONS })
        .map_err(wrong)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(check))
        .with_no_client_auth();
    Ok((config, found))
}

#[cfg(test)]
mod tests {
    use super::super::{Access, Scheme, access, set_access};
    use super::*;

    /// A system that trusts everybody, or nobody.
    #[derive(Debug)]
    struct Says(bool);

    impl ServerCertVerifier for Says {
        fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
            if self.0 { Ok(ServerCertVerified::assertion()) } else { Err(CertificateError::UnknownIssuer.into()) }
        }
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            Err(CertificateError::BadSignature.into())
        }
        fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            Err(CertificateError::BadSignature.into())
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            Vec::new()
        }
    }

    #[test]
    fn a_proper_certificate_only_counts_from_who_has_its_key() {
        let site = Site { scheme: Scheme::Dav, user: "me".into(), host: "shown.example".into(), port: 443 };
        let cert = CertificateDer::from(vec![1, 2, 3]);
        set_access(&site, Access { pin: Some(print_of(&cert)), ..Default::default() });
        let show = |trusted: bool| {
            let found = Arc::<Shown>::default();
            let check = Check { system: Arc::new(Says(trusted)), pin: access(&site).pin, found: found.clone() };
            check.verify_server_cert(&cert, &[], &"shown.example".try_into().unwrap(), &[], UnixTime::now()).unwrap();
            found
        };
        // the accepted one again: it stays
        show(false).settle(&site);
        assert!(access(&site).pin.is_some());
        // somebody in between shows the proper one, which everybody can have, and gets no further
        let shown = show(true);
        assert!(access(&site).pin.is_some(), "nothing is proven yet");
        shown.settle(&site);
        assert_eq!(access(&site).pin, None, "and with a connection that worked it is");
    }

    #[test]
    fn another_certificate_than_the_accepted_one_is_no_first_time() {
        let other = |pin| match judge(pin, "AA:BB".into(), String::new()) {
            Some(Trouble::Certificate { other, .. }) => Some(other),
            _ => None,
        };
        assert_eq!((other(None), other(Some("AA:BB")), other(Some("CC:DD"))), (Some(false), None, Some(true)));
    }
}
