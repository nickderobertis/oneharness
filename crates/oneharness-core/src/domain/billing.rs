//! Credential predicates for confidentiality domain billing.

use serde_json::Value;

/// A billing refusal deliberately contains no credential or diagnostic content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("billing")]
#[non_exhaustive]
pub struct BillingFailure;

/// Prepare the credential and isolated harness environment before any prompt leaves.
/// The operation performs I/O; its implementation lives at the I/O boundary.
pub use crate::io::billing::prepare;

/// Only a positive initialize account assertion permits the first user frame.
#[must_use]
pub fn claude_account_is_api_key(response: &Value) -> bool {
    let account = &response["response"]["response"]["account"];
    account["apiKeySource"] == "ANTHROPIC_API_KEY"
        && account["apiProvider"] == "firstParty"
        && (account.get("tokenSource").is_none() || account["tokenSource"] == "none")
}

/// Later account evidence must continue agreeing with the credential gate.
#[must_use]
pub fn claude_route_is_api_key(event: &Value) -> bool {
    if event["type"] == "system" && event["subtype"] == "init" {
        return event["apiKeySource"] == "ANTHROPIC_API_KEY";
    }
    if event["type"] == "api-request-route" {
        return event["credential"] == "key";
    }
    true
}
