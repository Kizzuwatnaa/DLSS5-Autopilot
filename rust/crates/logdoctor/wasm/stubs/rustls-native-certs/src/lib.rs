//! Empty stand-in for rustls-native-certs in the wasm32 build of the log doctor.
use rustls_pki_types::CertificateDer;

#[derive(Debug, Default)]
pub struct CertificateResult {
    pub certs: Vec<CertificateDer<'static>>,
    pub errors: Vec<String>,
}

/// No certificate store in a browser: nothing to load.
pub fn load_native_certs() -> CertificateResult {
    CertificateResult::default()
}
