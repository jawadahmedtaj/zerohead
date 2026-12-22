//! The installation's connector.key, with independent domains per company, integration and use.
use zerohead_connectors::{Secret, SecretKey, VaultError, open, seal};
use zerohead_core::{CompanyId, TrackerIntegrationId};

#[derive(Clone, Copy)]
pub enum Purpose {
    Credential,
    WebhookSecret,
}

impl Purpose {
    fn context<'a>(
        self,
        company: &'a CompanyId,
        integration: &'a TrackerIntegrationId,
    ) -> [&'a str; 5] {
        [
            "company",
            company.as_str(),
            "tracker",
            integration.as_str(),
            match self {
                Self::Credential => "credential",
                Self::WebhookSecret => "webhook_secret",
            },
        ]
    }

    pub fn seal(
        self,
        key: &SecretKey,
        company: &CompanyId,
        id: &TrackerIntegrationId,
        secret: &Secret,
    ) -> Result<String, VaultError> {
        seal(key, &self.context(company, id), secret)
    }

    pub fn open(
        self,
        key: &SecretKey,
        company: &CompanyId,
        id: &TrackerIntegrationId,
        sealed: &str,
    ) -> Result<Secret, VaultError> {
        open(key, &self.context(company, id), sealed)
    }
}
