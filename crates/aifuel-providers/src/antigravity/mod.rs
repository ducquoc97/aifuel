use super::{CatalogProvider, MonitoringFuture, ProviderMonitoring};
use aifuel_core::{ProviderKey, ProviderUsage};

mod agent_run;
pub(crate) use agent_run::ADAPTER as AGENT_RUN_ADAPTER;
mod registration;
pub(crate) use registration::ADAPTER as MCP_REGISTRATION_ADAPTER;

pub static DEFINITION: CatalogProvider = CatalogProvider::directory_sources(
    ProviderKey::Antigravity,
    &[".gemini/antigravity", ".gemini/antigravity-cli"],
);

// Antigravity's terms (section 6) forbid using its OAuth tokens in
// third-party software, so quota is never read: no credential file, no
// token refresh, no Code Assist call. The provider stays visible as an error.
pub(crate) fn collect(_service: &ProviderMonitoring) -> MonitoringFuture<'_> {
    Box::pin(async {
        ProviderUsage::error(
            ProviderKey::Antigravity,
            "Quota is not collected: Antigravity's terms forbid third-party use of its OAuth tokens. Check quota inside Antigravity.",
        )
    })
}
