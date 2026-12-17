//! 서버 키·인증서 생성, 기기 인증서 발급, TLS 1.3 설정(서버는 기기 인증서 검증, 기기는 서버 지문 고정).
use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, PublicKeyData, SerialNumber, SignatureAlgorithm,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::WebPkiClientVerifier;
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, ServerConfig, SignatureScheme};

use super::{random, sha};

#[expect(
    deprecated,
    reason = "작업 지시가 ring 백엔드를 지정. ring 서명 검증 목록은 이 함수로만 얻는다"
)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

fn err(e: impl std::fmt::Display) -> String {
    format!("TLS 설정 오류: {e}")
}

/// 서버 인증서(자체 서명 CA). 기기 인증서 발급과 서버 TLS에 같이 쓴다. 발급 시 같은 DN을 재구성한다.
fn host_params() -> CertificateParams {
    let mut p = CertificateParams::default();
    p.distinguished_name
        .push(DnType::CommonName, "seal-timer host");
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    p
}

/// 새 서버 키(PKCS#8 DER)와 인증서(DER).
pub(super) fn new_host() -> Result<(Vec<u8>, Vec<u8>), String> {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(err)?;
    let cert = host_params().self_signed(&key).map_err(err)?;
    Ok((key.serialize_der(), cert.der().to_vec()))
}

/// 새 기기 키(PKCS#8 DER)와 원시 공개키(P-256 비압축 65바이트).
pub(super) fn new_device_key() -> Result<(Vec<u8>, Vec<u8>), String> {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(err)?;
    Ok((key.serialize_der(), key.public_key_raw().to_vec()))
}

/// 기기가 보낸 P-256 원시 공개키.
struct DeviceKey<'a>(&'a [u8]);

impl PublicKeyData for DeviceKey<'_> {
    fn der_bytes(&self) -> &[u8] {
        self.0
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &PKCS_ECDSA_P256_SHA256
    }
}

/// P-256 비압축 점 형식인지(65바이트, 0x04 시작).
pub(super) fn device_key_ok(raw: &[u8]) -> bool {
    raw.len() == 65 && raw[0] == 4
}

/// UNIX 초의 UTC 날짜(연, 월, 일). 인증서 유효 기간은 날짜 단위다.
fn ymd(unix: i64) -> Result<(i32, u8, u8), String> {
    let d = jiff::Timestamp::from_second(unix)
        .map_err(err)?
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    Ok((i32::from(d.year()), d.month() as u8, d.day() as u8))
}

/// 기기 인증서 발급: CN=기기 ID, clientAuth 전용, `expires`(UNIX 초) 날짜까지.
pub(super) fn issue(
    host_key: &[u8],
    device_raw: &[u8],
    id: &str,
    now: i64,
    expires: i64,
) -> Result<Vec<u8>, String> {
    let key = KeyPair::try_from(host_key).map_err(err)?;
    let issuer = Issuer::new(host_params(), &key);
    let mut p = CertificateParams::default();
    p.distinguished_name.push(DnType::CommonName, id);
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let (y, m, d) = ymd(now - 86_400)?;
    p.not_before = rcgen::date_time_ymd(y, m, d);
    let (y, m, d) = ymd(expires)?;
    p.not_after = rcgen::date_time_ymd(y, m, d);
    p.serial_number = Some(SerialNumber::from_slice(&random::<16>()));
    p.use_authority_key_identifier_extension = true;
    let cert = p.signed_by(&DeviceKey(device_raw), &issuer).map_err(err)?;
    Ok(cert.der().to_vec())
}

/// 서버 TLS: 서버 인증서가 발급한 기기 인증서만 신뢰. 등록 경로 때문에 인증서 없는 연결도 받되 요청마다 구분한다.
pub(super) fn server_config(
    host_key: &[u8],
    host_cert: &[u8],
) -> Result<Arc<ServerConfig>, String> {
    let p = provider();
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(host_cert.to_vec()))
        .map_err(err)?;
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), p.clone())
        .allow_unauthenticated()
        .build()
        .map_err(err)?;
    let cfg = ServerConfig::builder_with_provider(p)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(err)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![CertificateDer::from(host_cert.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(host_key.to_vec())),
        )
        .map_err(err)?;
    Ok(Arc::new(cfg))
}

/// 기기 TLS: 서버 인증서 SHA-256이 초대의 지문과 같을 때만 연결. `auth`가 있으면 기기 인증서를 제시한다.
pub(super) fn client_config(
    pin: [u8; 32],
    auth: Option<(Vec<u8>, Vec<u8>)>,
) -> Result<Arc<ClientConfig>, String> {
    let p = provider();
    let b = ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(err)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { pin, provider: p }));
    let cfg = match auth {
        Some((cert, key)) => b
            .with_client_auth_cert(
                vec![CertificateDer::from(cert)],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
            )
            .map_err(err)?,
        None => b.with_no_client_auth(),
    };
    Ok(Arc::new(cfg))
}

/// 서버 인증서 고정 검증. 이름·체인은 보지 않고 지문과 핸드셰이크 서명만 확인한다.
#[derive(Debug)]
struct Pinned {
    pin: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if sha(end_entity) == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("SERVER_PIN_MISMATCH".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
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
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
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
