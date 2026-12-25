//! The TLS side: the client's settings, the check of the server's certificate, and key derivation.

use hmac::{Hmac, Mac};
use lean_browser_core::openvpn::{OpenVpnProfile, ServerName as WantedName};
use md5::Md5;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::{ring, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{
    CertificateDer, CertificateRevocationListDer, PrivateKeyDer, ServerName, TrustAnchor, UnixTime,
};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, InconsistentKeys, OtherError,
    SignatureScheme,
};
use sha1::Sha1;
use std::sync::Arc;
use webpki::{anchor_from_trusted_cert, EndEntityCert, KeyUsage};

/// 1.3.6.1.5.5.7.3.1
const SERVER_AUTH: &[u8] = &[43, 6, 1, 5, 5, 7, 3, 1];

pub fn client_config(profile: &OpenVpnProfile) -> Result<Arc<ClientConfig>, String> {
    let own = certificates("ca", &profile.ca)?;
    let anchors: Vec<_> = own
        .iter()
        .map(|cert| anchor_from_trusted_cert(cert).map(|a| a.to_owned()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("The <ca> certificate in this profile is not usable: {e}"))?;
    let revoked = match &profile.crl {
        Some(pem) => {
            let list = CertificateRevocationListDer::from_pem_slice(pem.as_bytes())
                .map_err(|_| "The <crl-verify> list in this profile is not readable")?;
            revoked_serials(&list).ok_or("The <crl-verify> list in this profile is not readable")?
        }
        None => Vec::new(),
    };
    // The successor needs a C toolchain for each platform. Servers rarely offer what it adds.
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let verifier = Verifier {
        own,
        anchors,
        revoked,
        require_server_cert: profile.require_server_cert,
        name: profile.server_name.clone(),
        provider: provider.clone(),
    };
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier));
    let mut config = match &profile.cert {
        Some((cert, key)) => {
            if key.contains("ENCRYPTED") {
                return Err(
                    "The private key in this profile is locked with a password, which LeanBrowser does not support"
                        .into(),
                );
            }
            let key = PrivateKeyDer::from_pem_slice(key.as_bytes())
                .map_err(|_| "The <key> in this profile is not readable")?;
            let unusable = |e| format!("The <cert> and <key> in this profile are not usable: {e}");
            let key = provider
                .key_provider
                .load_private_key(key)
                .map_err(unusable)?;
            // The certificate is for the server to judge. Some, such as VPN Gate's, are too old in
            // form for rustls to read, so only a clear mismatch counts here.
            let pair = CertifiedKey::new(certificates("cert", cert)?, key);
            let mismatch = rustls::Error::InconsistentKeys(InconsistentKeys::KeyMismatch);
            if pair.keys_match() == Err(mismatch.clone()) {
                return Err(unusable(mismatch));
            }
            config.with_client_cert_resolver(Arc::new(SingleCertAndKey::from(pair)))
        }
        None => config.with_no_client_auth(),
    };
    // OpenVPN clients do neither, and some servers and firewalls are strict about it.
    config.enable_sni = false;
    config.resumption = Resumption::disabled();
    Ok(Arc::new(config))
}

fn certificates(tag: &str, pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .filter(|certs| !certs.is_empty())
        .ok_or_else(|| format!("The <{tag}> certificate in this profile is not readable"))
}

/// Accepts what OpenVPN accepts: any certificate from the profile's own authority, whatever its
/// host name, unless the profile asks for more.
#[derive(Debug)]
struct Verifier {
    /// The certificates in the profile's `<ca>`, and the same ones in the form that checks need.
    own: Vec<CertificateDer<'static>>,
    anchors: Vec<TrustAnchor<'static>>,
    revoked: Vec<Vec<u8>>,
    require_server_cert: bool,
    name: Option<WantedName>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let reject = |why: String| {
            let error = OtherError(Arc::new(std::io::Error::other(why)));
            rustls::Error::InvalidCertificate(CertificateError::Other(error))
        };
        let cert = EndEntityCert::try_from(end_entity).map_err(|e| reject(e.to_string()))?;
        let usage = if self.require_server_cert {
            KeyUsage::required(SERVER_AUTH)
        } else {
            KeyUsage::server_auth()
        };
        let is_revoked = |serial: &[u8]| self.revoked.iter().any(|r| r == serial);
        let mut revoked = is_revoked(cert.serial());
        // A SoftEther server signs its own certificate, and that is then the <ca> as well.
        let is_own = !self.require_server_cert && self.own.iter().any(|own| own == end_entity);
        if !is_own {
            let path = cert
                .verify_for_usage(
                    self.provider.signature_verification_algorithms.all,
                    &self.anchors,
                    intermediates,
                    now,
                    usage,
                    None,
                    None,
                )
                .map_err(|e| reject(e.to_string()))?;
            revoked |= path
                .intermediate_certificates()
                .any(|c| is_revoked(c.serial()));
        }
        if revoked {
            return Err(reject("it has been withdrawn".into()));
        }
        if let Some(wanted) = &self.name {
            let parts = subject_parts(cert.subject()).unwrap_or_default();
            if !name_matches(wanted, &parts) {
                return Err(reject("it belongs to a different server".into()));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn name_matches(wanted: &WantedName, parts: &[(String, String)]) -> bool {
    // OpenVPN looks at the last common name.
    let common = parts.iter().rev().find(|(kind, _)| kind == "CN");
    let common = common.map(|(_, name)| name.as_str());
    match wanted {
        WantedName::Name(name) => common == Some(name),
        WantedName::NamePrefix(start) => common.is_some_and(|c| c.starts_with(start)),
        WantedName::Subject(subject) => {
            let parts: Vec<_> = parts.iter().map(|(k, v)| format!("{k}={v}")).collect();
            parts.join(", ") == *subject
        }
    }
}

/// Splits the first element off DER data: its tag, its content, and what follows.
fn der(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first >= 0x80 {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 {
            return None;
        }
        let (bytes, after) = rest.split_at_checked(count)?;
        length = bytes.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        rest = after;
    }
    let (content, rest) = rest.split_at_checked(length)?;
    Some((tag, content, rest))
}

/// The parts of a certificate's subject, such as ("CN", "server"). `None` if there is one that
/// this does not know.
fn subject_parts(mut subject: &[u8]) -> Option<Vec<(String, String)>> {
    let mut parts = Vec::new();
    // Some versions hand over the sequence, others its content.
    if let Some((0x30, content, [])) = der(subject) {
        subject = content;
    }
    while !subject.is_empty() {
        let (_, mut set, rest) = der(subject)?;
        subject = rest;
        while !set.is_empty() {
            let (_, pair, rest) = der(set)?;
            set = rest;
            let (_, oid, value) = der(pair)?;
            let (_, value, _) = der(value)?;
            let kind = match oid {
                [0x55, 4, 3] => "CN",
                [0x55, 4, 4] => "SN",
                [0x55, 4, 5] => "serialNumber",
                [0x55, 4, 6] => "C",
                [0x55, 4, 7] => "L",
                [0x55, 4, 8] => "ST",
                [0x55, 4, 9] => "street",
                [0x55, 4, 10] => "O",
                [0x55, 4, 11] => "OU",
                [0x55, 4, 12] => "title",
                [0x55, 4, 41] => "name",
                [0x55, 4, 42] => "GN",
                [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 1] => "emailAddress",
                _ => return None,
            };
            parts.push((kind.into(), String::from_utf8(value.to_vec()).ok()?));
        }
    }
    Some(parts)
}

/// The serial numbers in a revocation list. It came with the profile, so it is trusted as it is.
fn revoked_serials(list: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (_, list, _) = der(list)?;
    let (_, mut fields, _) = der(list)?;
    let mut sequences = 0;
    // An optional version, algorithm, issuer, one or two dates, and then the entries.
    let mut dates = 0;
    while !fields.is_empty() {
        let (tag, content, rest) = der(fields)?;
        fields = rest;
        match tag {
            0x17 | 0x18 => dates += 1,
            0x30 if dates > 0 => {
                let mut serials = Vec::new();
                let mut entries = content;
                while !entries.is_empty() {
                    let (_, entry, rest) = der(entries)?;
                    entries = rest;
                    let (_, serial, _) = der(entry)?;
                    serials.push(serial.to_vec());
                }
                return Some(serials);
            }
            0x30 => sequences += 1,
            _ => {}
        }
    }
    (sequences == 2 && dates > 0).then(Vec::new)
}

/// The key derivation of TLS 1.0, which OpenVPN uses for its own keys as well.
pub fn prf(secret: &[u8], label: &str, seeds: &[&[u8]], output: &mut [u8]) {
    let mut seed = label.as_bytes().to_vec();
    seed.extend(seeds.concat());
    let half = secret.len().div_ceil(2);
    let md5 = expand::<Hmac<Md5>>(&secret[..half], &seed, output.len());
    let sha1 = expand::<Hmac<Sha1>>(&secret[secret.len() - half..], &seed, output.len());
    for ((out, a), b) in output.iter_mut().zip(md5).zip(sha1) {
        *out = a ^ b;
    }
}

fn expand<M: Mac + hmac::digest::KeyInit>(secret: &[u8], seed: &[u8], length: usize) -> Vec<u8> {
    let mac = |parts: &[&[u8]]| {
        let mut mac = <M as Mac>::new_from_slice(secret).expect("HMAC takes any key");
        parts.iter().for_each(|part| mac.update(part));
        mac.finalize().into_bytes()
    };
    let mut output = Vec::new();
    let mut a = mac(&[seed]);
    while output.len() < length {
        output.extend(mac(&[&a, seed]));
        a = mac(&[&a]);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_keys_like_tls_1_0() {
        // The same as `openssl kdf -keylen 104 -kdfopt digest:MD5-SHA1 ... TLS1-PRF`.
        let mut output = [0; 104];
        prf(&[0xab; 48], "PRF Testvector", &[&[0xcd; 64]], &mut output);
        assert_eq!(
            output[..8],
            [0xd3, 0xd4, 0xd1, 0xe3, 0x49, 0xb5, 0xd5, 0x15]
        );
        assert_eq!(
            output[96..],
            [0x1a, 0xfb, 0xc6, 0x55, 0xa8, 0xc9, 0xa0, 0x13]
        );
    }

    #[test]
    fn reads_revocation_lists() {
        let read = |pem: &str| {
            let list = CertificateRevocationListDer::from_pem_slice(pem.as_bytes()).unwrap();
            revoked_serials(&list)
        };
        assert_eq!(read(REVOKES_ONE), Some(vec![vec![0x12, 0x34]]));
        assert_eq!(read(REVOKES_NONE), Some(vec![]));
        assert_eq!(revoked_serials(b"0"), None);
    }

    #[test]
    fn compares_names() {
        let parts = [("C", "NL"), ("O", "VPN"), ("CN", "nl-12")].map(|(k, v)| (k.into(), v.into()));
        let matches = |wanted| name_matches(&wanted, &parts);
        assert!(matches(WantedName::Name("nl-12".into())));
        assert!(!matches(WantedName::Name("nl-1".into())));
        assert!(matches(WantedName::NamePrefix("nl-".into())));
        assert!(!matches(WantedName::NamePrefix("de-".into())));
        assert!(matches(WantedName::Subject("C=NL, O=VPN, CN=nl-12".into())));
        assert!(!matches(WantedName::Subject("CN=nl-12".into())));
        assert!(!name_matches(&WantedName::Name("".into()), &[]));
    }

    const REVOKES_ONE: &str = "\
-----BEGIN X509 CRL-----
MIG9MGQCAQEwCgYIKoZIzj0EAwIwDTELMAkGA1UEAwwCQ0EXDTI2MTIyNTE1MDA1
MFoXDTI3MDEyNDE1MDA1MFowFTATAgISNBcNMjYxMjI1MTUwMDUwWqAPMA0wCwYD
VR0UBAQCAhABMAoGCCqGSM49BAMCA0kAMEYCIQDlDOCdxexp7SODO7e2W+rEtO1O
zum8ScgqzGGEe7FcfAIhAMJ0B2LsfLLhzTEJIAf41RRIbLjECswazZUnSOGXJVxp
-----END X509 CRL-----
";
    const REVOKES_NONE: &str = "\
-----BEGIN X509 CRL-----
MIGlME0CAQEwCgYIKoZIzj0EAwIwDTELMAkGA1UEAwwCQ0EXDTI2MTIyNTE1MDA1
MFoXDTI3MDEyNDE1MDA1MFqgDzANMAsGA1UdFAQEAgIQADAKBggqhkjOPQQDAgNI
ADBFAiABAFXlEdV3/8cGlAneuPew2rnXvAqgGGTQA1hQb+qowAIhANRPMeI19TUL
sBw5qEuhC9/SHH/nn+tHw0lApO2JA2bd
-----END X509 CRL-----
";
}
