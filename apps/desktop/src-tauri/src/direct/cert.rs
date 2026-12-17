//! The ACME account, issued key and any pending TXT record ID are checkpointed
//! in the existing Mac Keychain vault. No certificate files or shell commands.
use super::{Config, Result, Service, checkpoint, dns, report};
use crate::auth;
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder,
    OrderStatus, RetryPolicy,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self, ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
    },
};
use x509_parser::prelude::{FromDer, X509Certificate};

const BAD: &str = "证书链、域名或私钥未通过校验。";
const ACME: &str = "无法连接 Let's Encrypt 或创建订单。请检查 Mac 时间及出站 HTTPS。";
const VERIFY: &str = "域名验证未通过。请检查阿里云是否为权威 DNS、CAA 限制和 TXT 传播情况。";
const WAIT: &str = "申请证书超时。请检查权威 DNS 与 Mac 的网络。";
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
    pub fn acceptor(&self, host: &str) -> Result<TlsAcceptor> {
        self.validated(host).map(|(a, _, _)| a)
    }
    fn validated(&self, host: &str) -> Result<(TlsAcceptor, u64, u64)> {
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
        Ok((TlsAcceptor::from(Arc::new(config)), start, end))
    }
}

pub async fn cleanup(h: &Service, client: &Client, c: &mut Config) -> Result<()> {
    if let Some(id) = &c.pending_txt {
        dns::remove_challenge(client, &c.form, id)
            .await
            .map_err(|_| "未能移除本次临时 TXT，请检查 DeleteDomainRecord 权限后重试。")?;
        c.pending_txt = None;
        checkpoint(h, c).await?;
    }
    Ok(())
}

async fn issue(h: &Service, client: &Client, c: &mut Config) -> Result<Bundle> {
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
            let mut challenge = entry.challenge(ChallengeType::Dns01).ok_or(VERIFY)?;
            if challenge.identifier().to_string() != host || c.pending_txt.is_some() {
                return Err(VERIFY.into());
            }
            let value = challenge.key_authorization().dns_value();
            c.pending_txt = Some(dns::add_challenge(client, &c.form, &value).await?);
            checkpoint(h, c).await?;
            report(h, "已创建临时 TXT，等待 DNS 传播（约 90 秒）").await;
            sleep(Duration::from_secs(if cfg!(test) { 0 } else { 90 })).await;
            report(h, "正在验证域名并签发证书").await;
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

pub async fn ensure(h: &Service, client: &Client, c: &mut Config) -> Result<()> {
    cleanup(h, client, c).await?;
    let now = auth::now();
    if c.cert.as_ref().is_some_and(|b| now < b.renew_at) {
        return Ok(());
    }
    if c.retry_after > now {
        return Err("证书上次申请未完成，正在等待下次自动续期时间。".into());
    }
    c.retry_after = now + 21600;
    checkpoint(h, c).await?;
    report(h, "正在向 Let's Encrypt 申请证书").await;
    let result = timeout(Duration::from_secs(420), issue(h, client, c))
        .await
        .unwrap_or_else(|_| Err(WAIT.into()));
    if let Ok(bundle) = result.as_ref() {
        c.cert = Some(bundle.clone());
        c.retry_after = 0;
    }
    // Cleanup also runs on rejected authorizations, issuance timeouts and retries.
    let save = checkpoint(h, c).await;
    let cleaned = cleanup(h, client, c).await;
    save?;
    cleaned?;
    result.map(|_| ())
}
