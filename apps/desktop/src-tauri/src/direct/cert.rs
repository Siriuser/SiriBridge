//! TLS-ALPN-01 uses the same listener as the application. No DNS provider access.
use super::{
    Config, Result, Service, checkpoint,
    server::{Control, PROTOCOL, Tls},
};
use crate::auth;
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder,
    OrderStatus, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_rustls::rustls::{
    self, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use x509_parser::prelude::{FromDer, X509Certificate};

const BAD: &str = "证书链、域名或私钥未通过校验。";
const ACME: &str = "无法连接 Let's Encrypt 或创建订单。请检查 Mac 时间及出站 HTTPS。";
const VERIFY: &str =
    "域名验证未通过。请确认域名指向家中公网 IP，公网 TCP 443 转发到本机且中途没有其他 HTTPS 服务。";
const WAIT: &str = "申请证书超时，请检查域名、TCP 443 和 Mac 网络。";
#[derive(Clone, Serialize, Deserialize)]
pub struct Bundle {
    pub chain: String,
    pub key: String,
    pub expires: u64,
    pub renew_at: u64,
}
impl Bundle {
    pub fn parse(host: &str, chain: String, key: String) -> Result<Self> {
        let mut b = Self {
            chain,
            key,
            expires: 0,
            renew_at: 0,
        };
        let (_, start, end) = b.validated(host)?;
        b.expires = end;
        b.renew_at = end.saturating_sub((end - start) / 3);
        Ok(b)
    }
    pub fn acceptor(&self, host: &str) -> Result<Tls> {
        self.validated(host).map(|(a, _, _)| a)
    }
    fn validated(&self, host: &str) -> Result<(Tls, u64, u64)> {
        let certs = CertificateDer::pem_slice_iter(self.chain.as_bytes())
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| BAD)?;
        let leaf = certs.first().ok_or(BAD)?;
        let parsed = rustls::server::ParsedCertificate::try_from(leaf).map_err(|_| BAD)?;
        let name = ServerName::try_from(host).map_err(|_| BAD)?;
        rustls::client::verify_server_name(&parsed, &name).map_err(|_| BAD)?;
        let (_, x) = X509Certificate::from_der(leaf.as_ref()).map_err(|_| BAD)?;
        let start = x.validity().not_before.timestamp().max(0) as u64;
        let end = x.validity().not_after.timestamp().max(0) as u64;
        if !(start..end).contains(&auth::now()) {
            return Err("证书已过期或尚未生效。".into());
        }
        let key = PrivateKeyDer::from_pem_slice(self.key.as_bytes()).map_err(|_| BAD)?;
        // Use the same ring provider on both macOS architectures. It supports
        // TLS 1.2/1.3 with classical key exchange on Intel and Apple Silicon.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|_| BAD)?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|_| BAD)?;
        Ok((Arc::new(config), start, end))
    }
}

pub fn challenge_tls(host: &str, digest: &[u8]) -> Result<Tls> {
    let mut params = rcgen::CertificateParams::new(vec![host.to_owned()]).map_err(|_| BAD)?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .custom_extensions
        .push(rcgen::CustomExtension::new_acme_identifier(digest));
    let key = rcgen::KeyPair::generate().map_err(|_| BAD)?;
    let leaf = params.self_signed(&key).map_err(|_| BAD)?;
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    // RFC 8737 requires a critical ACME extension. This ephemeral certificate
    // and signing key are created together and served only to acme-tls/1.
    let signing_key = provider
        .key_provider
        .load_private_key(PrivateKeyDer::Pkcs8(key.serialize_der().into()))
        .map_err(|_| BAD)?;
    let cert = rustls::sign::CertifiedKey::new(vec![leaf.der().clone()], signing_key);
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| BAD)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(cert)));
    config.alpn_protocols = vec![PROTOCOL.to_vec()];
    Ok(Arc::new(config))
}

async fn issue(h: &Service, listener: &Control, c: &mut Config) -> Result<Bundle> {
    #[cfg(not(test))]
    let builder = Account::builder().map_err(|_| ACME)?;
    #[cfg(test)]
    let builder = Account::builder_with_http(Box::new(super::tests::Issuer::default()));
    let account = if let Some(secret) = &c.account {
        builder
            .from_credentials(serde_json::from_str(secret).map_err(|_| ACME)?)
            .await
            .map_err(|_| ACME)?
    } else {
        let (a, creds) = builder
            .create(
                &NewAccount {
                    contact: &[],
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                LetsEncrypt::Production.url().to_string(),
                None,
            )
            .await
            .map_err(|_| ACME)?;
        c.account = Some(serde_json::to_string(&creds).map_err(|_| ACME)?);
        checkpoint(h, c).await?;
        a
    };
    let host = c.form.host();
    let ids = [Identifier::Dns(host.clone())];
    let mut order = account
        .new_order(&NewOrder::new(&ids))
        .await
        .map_err(|_| ACME)?;
    {
        let mut entries = order.authorizations();
        while let Some(entry) = entries.next().await {
            let mut entry = entry.map_err(|_| ACME)?;
            match entry.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                _ => return Err(VERIFY.into()),
            }
            let mut challenge = entry.challenge(ChallengeType::TlsAlpn01).ok_or(VERIFY)?;
            if challenge.identifier().to_string() != host {
                return Err(VERIFY.into());
            }
            let auth = challenge.key_authorization();
            listener.challenge(Some(challenge_tls(&host, auth.digest().as_ref())?));
            challenge.set_ready().await.map_err(|_| VERIFY)?;
        }
    }
    let retry = RetryPolicy::new().timeout(Duration::from_secs(90));
    if order.poll_ready(&retry).await.map_err(|_| VERIFY)? != OrderStatus::Ready {
        return Err(VERIFY.into());
    }
    let key = order.finalize().await.map_err(|_| ACME)?;
    let chain = order.poll_certificate(&retry).await.map_err(|_| ACME)?;
    Bundle::parse(&host, chain, key)
}

pub async fn ensure(h: &Service, listener: &Control, c: &mut Config) -> Result<()> {
    if let Some(b) = &c.cert
        && b.renew_at > auth::now()
    {
        return Ok(());
    }
    c.retry_after = auth::now() + 21600;
    checkpoint(h, c).await?;
    let result = timeout(Duration::from_secs(220), issue(h, listener, c))
        .await
        .unwrap_or_else(|_| Err(WAIT.into()));
    listener.challenge(None);
    let bundle = result?;
    c.cert = Some(bundle);
    c.retry_after = 0;
    checkpoint(h, c).await
}
