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
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 and Spike evidence prescribe the captured Claude initialize accounts as the protocol source; domains_billing replays those captures through the real runner gate.
pub fn claude_account_is_api_key(response: &Value) -> bool {
    let account = &response["response"]["response"]["account"];
    response["response"]["subtype"] == "success"
        && account["apiKeySource"] == "ANTHROPIC_API_KEY"
        && account["apiProvider"] == "firstParty"
        && (account.get("tokenSource").is_none() || account["tokenSource"] == "none")
}

/// Later account evidence must continue agreeing with the credential gate.
#[must_use]
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 freezes the init and api-request-route predicates from spike-harness-auth-writes; the merge-path domain billing journeys replay the captured evidence.
pub fn claude_route_does_not_contradict_api_key(event: &Value) -> bool {
    if event["type"] == "system" && event["subtype"] == "init" {
        return event["apiKeySource"] == "ANTHROPIC_API_KEY";
    }
    if event["type"] == "api-request-route" {
        return event["credential"] == "key";
    }
    true
}

// The subscription capture lacks tokenSource; absence is not evidence of an API key.
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] The subscription account fields come from the spike-harness-auth-writes capture in fixtures/billing-accounts.json; the domain journey replays it and rejects the API-key capture as required by c24.1.
pub(crate) fn claude_account_is_compatible_with_subscription(response: &Value) -> bool {
    let account = &response["response"]["response"]["account"];
    response["response"]["subtype"] == "success"
        && account["apiProvider"] == "firstParty"
        && (account.get("apiKeySource").is_none() || account["apiKeySource"] == "none")
}

// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 defines init/api-request-route credential evidence; c24.1 requires subscription/API-key mismatch refusal, and subscription domain journeys exercise both contradictory event kinds.
pub(crate) fn claude_route_does_not_contradict_subscription(event: &Value) -> bool {
    if event["type"] == "system" && event["subtype"] == "init" {
        return event.get("apiKeySource").is_none() || event["apiKeySource"] == "none";
    }
    if event["type"] == "api-request-route" {
        // A route must name its credential: an absent, empty or non-string
        // one is no evidence the request stayed off the API key.
        return event["credential"]
            .as_str()
            .is_some_and(|credential| !credential.is_empty() && credential != "key");
    }
    true
}
