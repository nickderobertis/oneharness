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

/// The stored OpenAI key of a Codex `auth.json` that logs in by API key alone:
/// `auth_mode` `apikey`, a non-empty `OPENAI_API_KEY`, and no non-empty
/// `tokens` (a ChatGPT login's). Anything else, absent fields included, is
/// no evidence and yields `None`.
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] The auth.json fields are the store a real `codex login --with-api-key` writes, which Codex publishes no schema for; the domain_codex journeys replay a passing store and each refused shape through the real binary.
pub(crate) fn codex_stored_api_key(auth: &Value) -> Option<&str> {
    let empty_tokens = match auth.get("tokens") {
        None | Some(Value::Null) => true,
        Some(Value::Object(tokens)) => tokens.values().all(|value| match value {
            Value::Null => true,
            Value::String(text) => text.is_empty(),
            Value::Object(map) => map.is_empty(),
            Value::Array(items) => items.is_empty(),
            _ => false,
        }),
        Some(_) => false,
    };
    let key = auth.get("OPENAI_API_KEY")?.as_str()?;
    (auth.get("auth_mode")? == "apikey" && empty_tokens && !key.is_empty()).then_some(key)
}

/// The Codex `config.toml` keys that would route a turn to another provider
/// or endpoint, refused wherever they appear in the overlay (a profile's too).
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Codex ships no machine-readable config schema this crate could derive these keys from, so the list is written out once here and read by every caller, and domain_codex refuses each one, top-level, in a profile and in an array of tables, through the built binary.
pub(crate) const CODEX_ROUTING_KEYS: [&str; 4] = [
    "model_provider",
    "model_providers",
    "chatgpt_base_url",
    "openai_base_url",
];

/// Whether a sealed Codex home's `config.toml` holds the API-key overlay
/// (`forced_login_method = "api"`, `cli_auth_credentials_store = "file"`,
/// `[analytics] enabled = false`) and no [`CODEX_ROUTING_KEYS`] entry.
pub(crate) fn codex_overlay_is_api_key_only(config: &toml::Table) -> bool {
    // Every table at any depth, arrays of arrays included.
    fn routes(table: &toml::Table) -> bool {
        table
            .iter()
            .any(|(key, value)| CODEX_ROUTING_KEYS.contains(&key.as_str()) || nested(value))
    }
    fn nested(value: &toml::Value) -> bool {
        match value {
            toml::Value::Table(table) => routes(table),
            toml::Value::Array(items) => items.iter().any(nested),
            _ => false,
        }
    }
    config
        .get("forced_login_method")
        .and_then(toml::Value::as_str)
        == Some("api")
        && config
            .get("cli_auth_credentials_store")
            .and_then(toml::Value::as_str)
            == Some("file")
        && config
            .get("analytics")
            .and_then(|analytics| analytics.get("enabled"))
            .and_then(toml::Value::as_bool)
            == Some(false)
        && !routes(config)
}

/// The `request_id` of the prompt-less `initialize` request a sealed Claude
/// Code run's billing gate sends before any prompt.
pub(crate) const CLAUDE_BILLING_REQUEST_ID: &str = "oneharness-billing";

/// Whether a sealed Claude Code run's `stdout` holds the answer to its
/// billing gate's `initialize` request: absent, the harness ended before the
/// gate could pass, so no prompt was ever sent.
#[must_use]
pub(crate) fn claude_billing_answered(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        serde_json::from_str::<Value>(line).is_ok_and(|event| {
            event["type"] == "control_response"
                && event["response"]["request_id"] == CLAUDE_BILLING_REQUEST_ID
        })
    })
}

/// Whether one line of a Codex turn's stream says the provider refused its
/// key: an `error` or `turn.failed` event (or the app-server's `error`
/// notification) naming the status `401` or `invalid_api_key`. A key revoked
/// after the pre-spawn check surfaces here first, while Codex is still
/// retrying.
///
/// `401` counts only as a status of its own ([`names_status_401`]): the same
/// events carry ports, request ids and ray ids, and a retry naming
/// `ws://127.0.0.1:40123/...` is a refused transport, not a refused key.
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] The event shapes are those of a real `codex exec --json` turn on a refused key, which Codex publishes no schema for; that turn is checked in as crates/oneharness-e2e/tests/fixtures/codex-invalid-key.stdout.jsonl, which the domain_codex journey replays through the real runner.
pub(crate) fn codex_event_rejects_key(event: &Value) -> bool {
    let failure = match (event["type"].as_str(), event["method"].as_str()) {
        (Some("error"), _) => &event["message"],
        (Some("turn.failed"), _) => &event["error"],
        (_, Some("error")) => &event["params"],
        _ => return false,
    };
    let text = failure.to_string();
    names_status_401(&text) || text.contains("invalid_api_key")
}

/// Whether `text` holds `401` as a token of its own: not part of a longer
/// number or identifier (`40123`, `req_a401b`), and not a port, address or
/// path component (`:401`, `.401`, `/401`).
fn names_status_401(text: &str) -> bool {
    let bytes = text.as_bytes();
    let joins = |byte: u8| byte.is_ascii_alphanumeric() || b"_-.:/".contains(&byte);
    text.match_indices("401").any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + 3).copied();
        !before.is_some_and(joins) && !after.is_some_and(joins)
    })
}

/// Why a sealed run ended `billing`, as its `error` states it. Each message is
/// written here, never quoted from a harness or a provider, so it holds no
/// credential and no content: the sealed outward shape keeps an `error` only
/// when it is one of these, or an [`IncompleteCheck`] message, word for word
/// ([`authored_error`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BillingEnd {
    /// Before the start, the credential was missing, not the declared kind, or
    /// refused by its check.
    NotProven,
    /// A Codex turn's stream stated its key was refused.
    KeyRefused,
    /// A Claude Code turn ended, or was cancelled, without answering the
    /// handshake sent before the prompt. One still running at the handshake's
    /// deadline is [`IncompleteCheck::Handshake`] instead.
    HandshakeUnanswered,
    /// A Claude Code handshake or later event named a disallowed account or
    /// route.
    AccountOrRoute,
    /// The transcript a Claude Code turn left contradicts its handshake.
    TranscriptContradicts,
    /// A started turn the runner held to no more specific reading.
    Unheld,
}

impl BillingEnd {
    const ALL: [BillingEnd; 6] = [
        BillingEnd::NotProven,
        BillingEnd::KeyRefused,
        BillingEnd::HandshakeUnanswered,
        BillingEnd::AccountOrRoute,
        BillingEnd::TranscriptContradicts,
        BillingEnd::Unheld,
    ];

    /// The `error` naming `harness` and what was found.
    #[must_use]
    pub(crate) fn error(self, harness: &str) -> String {
        let found = match self {
            BillingEnd::NotProven => {
                return format!(
                    "billing: harness `{harness}` was not run: the credential its domain declares \
                     is missing, is not the declared kind, or was refused by its check; no prompt \
                     was sent"
                )
            }
            BillingEnd::KeyRefused => {
                "its provider refused the domain's key (a stream event stating 401 or \
                 invalid_api_key); the turn was stopped there"
            }
            BillingEnd::HandshakeUnanswered => {
                "it never answered the billing handshake sent before the prompt, so no prompt \
                 was sent"
            }
            BillingEnd::AccountOrRoute => {
                "its billing handshake or a later event reported an account or route the domain \
                 does not allow"
            }
            BillingEnd::TranscriptContradicts => {
                "the transcript it left contradicts the credential its billing handshake reported"
            }
            BillingEnd::Unheld => "its turn could not be held to the domain's billing",
        };
        format!("billing: harness `{harness}` ended because {found}")
    }
}

/// Why a started sealed turn the runner stopped `billing` ended, read from
/// its `stdout` alone.
#[must_use]
pub(crate) fn started_billing_end(harness: &str, stdout: &str) -> BillingEnd {
    match harness {
        "codex"
            if stdout.lines().any(|line| {
                serde_json::from_str::<Value>(line)
                    .is_ok_and(|event| codex_event_rejects_key(&event))
            }) =>
        {
            BillingEnd::KeyRefused
        }
        "claude-code" if !claude_billing_answered(stdout) => BillingEnd::HandshakeUnanswered,
        "claude-code" => BillingEnd::AccountOrRoute,
        _ => BillingEnd::Unheld,
    }
}

/// The step of a sealed credential check that could not complete: a key
/// source outside the live area that is there but cannot be read, a login
/// that never exited, or a provider or harness that never answered. What the live area
/// holds is no such step: a planted link there refuses the run, and any file
/// in it that cannot be read already ends a sealed run as a usage error. Such a
/// check learned nothing about the credential, so its run is no `billing`
/// refusal: it reports `spawn-error`, a candidate that could not be started,
/// and a chain moves to its next entry, whose own check runs before it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncompleteCheck {
    /// The variant's key source exists but could not be read.
    KeySource,
    /// The harness's own login did not run to an exit.
    Login,
    /// The prompt-less key check got no answer from its provider.
    KeyCheck,
    /// A running Claude Code had not answered the billing handshake at its
    /// deadline.
    Handshake,
}

impl IncompleteCheck {
    const ALL: [IncompleteCheck; 4] = [
        IncompleteCheck::KeySource,
        IncompleteCheck::Login,
        IncompleteCheck::KeyCheck,
        IncompleteCheck::Handshake,
    ];

    /// The `error` naming `harness` and the step, and no path or value.
    #[must_use]
    pub(crate) fn error(self, harness: &str) -> String {
        let what = match self {
            IncompleteCheck::KeySource => "the file its key is read from could not be read",
            IncompleteCheck::Login => "its login did not run to an exit",
            IncompleteCheck::KeyCheck => "the provider's key check got no answer",
            IncompleteCheck::Handshake => "its billing handshake was not answered in time",
        };
        format!(
            "harness `{harness}` was not run: its credential check could not complete ({what}); \
             this is no billing refusal, and no prompt was sent"
        )
    }
}

/// Whether `error` is, word for word, one oneharness writes for `harness` in
/// this module: the only `error` a sealed run's outward report keeps.
#[must_use]
pub(crate) fn authored_error(harness: &str, error: &str) -> bool {
    BillingEnd::ALL
        .iter()
        .any(|end| end.error(harness) == error)
        || IncompleteCheck::ALL
            .iter()
            .any(|step| step.error(harness) == error)
}

/// Which login a sealed Cursor run would bill, settled before any prompt
/// leaves: none at all, the one the domain declares, or another (or two at
/// once, when which one the run would use cannot be proven).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorLogin {
    Absent,
    Declared,
    Other,
}

/// Whether the run would pass Cursor a key (`CURSOR_API_KEY`, selected
/// through every layer the run's environment is built from).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorKey {
    Passed,
    NotPassed,
}

/// The login a sealed Cursor run holds, from the key the run would pass and
/// the login stored in its own scratch configuration (`stored`, Cursor's
/// `auth.json`): a stored login holding `apiKey` is a key's, one holding only
/// tokens is a subscription's. A field that is null or empty holds no
/// credential, as if absent. A stored document that is not an object, whose
/// `apiKey`, `accessToken` or `refreshToken` is neither a string nor null, or
/// that holds something but none of those three, is not a login whose kind
/// can be proven, so it is [`CursorLogin::Other`]: should Cursor rename its
/// fields, a stored login ends the turn `billing` rather than passing for no
/// login at all. Both shapes are the real command's own, recorded by the
/// `skill_isolation` Cursor journey from an `--api-key` and an
/// `--auth-token` login.
pub(crate) fn cursor_login(
    declared: crate::domain::config::Billing,
    key: CursorKey,
    stored: Option<&Value>,
) -> CursorLogin {
    use crate::domain::config::Billing;
    const FIELDS: [&str; 3] = ["apiKey", "accessToken", "refreshToken"];
    if let Some(login) = stored {
        let well_formed = login.as_object().is_some_and(|fields| {
            FIELDS.iter().all(|field| {
                fields
                    .get(*field)
                    .is_none_or(|value| value.is_string() || value.is_null())
            })
        });
        let holds_something = login.as_object().is_some_and(|fields| {
            fields
                .values()
                .any(|value| !value.is_null() && value.as_str() != Some(""))
        });
        let known = FIELDS
            .iter()
            .any(|field| login[*field].as_str().is_some_and(|v| !v.is_empty()));
        if !well_formed || (holds_something && !known) {
            return CursorLogin::Other;
        }
    }
    let text = |value: &Value, field: &str| value[field].as_str().is_some_and(|v| !v.is_empty());
    let stored = stored.filter(|login| FIELDS.iter().any(|field| text(login, field)));
    let held = match (key, stored) {
        (CursorKey::NotPassed, None) => return CursorLogin::Absent,
        (CursorKey::Passed, Some(_)) => return CursorLogin::Other,
        (CursorKey::Passed, None) => Billing::ApiKey,
        (CursorKey::NotPassed, Some(login)) if text(login, "apiKey") => Billing::ApiKey,
        (CursorKey::NotPassed, Some(_)) => Billing::Subscription,
    };
    if held == declared {
        CursorLogin::Declared
    } else {
        CursorLogin::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cursor_login_is_the_declared_one_only_when_it_is_the_one_login_of_that_kind() {
        use crate::domain::config::Billing::{ApiKey, Subscription};
        use CursorKey::{NotPassed, Passed};
        let tokens = json!({"accessToken": "t", "refreshToken": "r"});
        let keyed = json!({"accessToken": "t", "apiKey": "k"});
        let empty = json!({"accessToken": ""});
        // The real command's `--auth-token` login, beside its tokens.
        let given = json!({"accessToken": "t", "refreshToken": "t", "givenTokenDigest": "d"});
        assert_eq!(cursor_login(ApiKey, NotPassed, None), CursorLogin::Absent);
        assert_eq!(
            cursor_login(ApiKey, NotPassed, Some(&empty)),
            CursorLogin::Absent
        );
        assert_eq!(cursor_login(ApiKey, Passed, None), CursorLogin::Declared);
        assert_eq!(
            cursor_login(ApiKey, NotPassed, Some(&keyed)),
            CursorLogin::Declared
        );
        assert_eq!(
            cursor_login(ApiKey, NotPassed, Some(&tokens)),
            CursorLogin::Other
        );
        assert_eq!(
            cursor_login(ApiKey, Passed, Some(&keyed)),
            CursorLogin::Other
        );
        assert_eq!(
            cursor_login(Subscription, NotPassed, Some(&tokens)),
            CursorLogin::Declared
        );
        assert_eq!(
            cursor_login(Subscription, NotPassed, Some(&keyed)),
            CursorLogin::Other
        );
        assert_eq!(
            cursor_login(Subscription, NotPassed, Some(&given)),
            CursorLogin::Declared
        );
        assert_eq!(
            cursor_login(ApiKey, NotPassed, Some(&json!({"apiKey": null, "x": ""}))),
            CursorLogin::Absent
        );
        assert_eq!(cursor_login(Subscription, Passed, None), CursorLogin::Other);
        assert_eq!(
            cursor_login(Subscription, Passed, Some(&tokens)),
            CursorLogin::Other
        );
        // A document whose kind cannot be proven is never taken for absent.
        for malformed in [
            json!("token"),
            json!([]),
            json!({"apiKey": 7}),
            json!({"accessToken": {"t": 1}}),
            // A token login whose fields were renamed, or any login under
            // names this reader does not know.
            json!({"sessionToken": "t", "givenTokenDigest": "d"}),
            json!({"expiresAt": 1}),
        ] {
            assert_eq!(
                cursor_login(Subscription, NotPassed, Some(&malformed)),
                CursorLogin::Other,
                "{malformed}"
            );
        }
    }

    #[test]
    fn only_the_gates_own_control_response_answers_it() {
        let answer = json!({"type": "control_response", "response": {"request_id": CLAUDE_BILLING_REQUEST_ID, "subtype": "success"}});
        assert!(claude_billing_answered(&format!("noise\n{answer}\n")));
        let other = json!({"type": "control_response", "response": {"request_id": "other"}});
        assert!(!claude_billing_answered(&other.to_string()));
        assert!(!claude_billing_answered(""));
    }

    #[test]
    fn a_stored_login_is_an_api_key_only_with_a_key_and_no_tokens() {
        let key = json!({"auth_mode": "apikey", "OPENAI_API_KEY": "k", "tokens": null});
        assert_eq!(codex_stored_api_key(&key), Some("k"));
        let emptied =
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": "k", "tokens": {"id_token": ""}});
        assert_eq!(codex_stored_api_key(&emptied), Some("k"));
        for refused in [
            json!({"auth_mode": "chatgpt", "OPENAI_API_KEY": "k"}),
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": ""}),
            json!({"auth_mode": "apikey"}),
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": "k", "tokens": {"access_token": "t"}}),
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": "k", "tokens": "t"}),
            json!({"OPENAI_API_KEY": "k"}),
        ] {
            assert_eq!(codex_stored_api_key(&refused), None, "{refused}");
        }
    }

    #[test]
    fn the_overlay_must_hold_all_three_settings_and_route_nowhere() {
        let base = "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n[analytics]\nenabled = false\n";
        assert!(codex_overlay_is_api_key_only(&base.parse().unwrap()));
        for refused in [
            base.replace("\"api\"", "\"chatgpt\""),
            base.replace("\"file\"", "\"keyring\""),
            base.replace("enabled = false", "enabled = true"),
            format!("model_provider = \"x\"\n{base}"),
            format!("{base}[profiles.p]\nopenai_base_url = \"http://x\"\n"),
            format!("synthetic = [[{{ model_provider = \"x\" }}]]\n{base}"),
        ] {
            assert!(
                !codex_overlay_is_api_key_only(&refused.parse().unwrap()),
                "{refused}"
            );
        }
    }

    #[test]
    fn only_a_failure_naming_the_key_rejects_it() {
        assert!(codex_event_rejects_key(
            &json!({"type": "error", "message": "unexpected status 401 Unauthorized"})
        ));
        assert!(codex_event_rejects_key(
            &json!({"type": "turn.failed", "error": {"message": "auth error code: invalid_api_key"}})
        ));
        assert!(codex_event_rejects_key(
            &json!({"method": "error", "params": {"error": {"message": "401"}}})
        ));
        assert!(!codex_event_rejects_key(
            &json!({"type": "error", "message": "stream disconnected"})
        ));
        assert!(!codex_event_rejects_key(
            &json!({"type": "item.completed", "item": {"type": "error", "message": "401"}})
        ));
    }

    #[test]
    fn a_retry_whose_port_or_ids_hold_401_does_not_reject_the_key() {
        for port in ["40123", "34015", "54017", "401"] {
            let retry = json!({"type": "error", "message": format!(
                "Reconnecting... 1/5 (unexpected status 404 Not Found: , url: ws://127.0.0.1:{port}/v1/responses, request id: req_a401b)"
            )});
            assert!(!codex_event_rejects_key(&retry), "{retry}");
        }
        assert!(codex_event_rejects_key(&json!({"type": "error", "message":
            "Reconnecting... 1/5 (unexpected status 401 Unauthorized, url: ws://127.0.0.1:40123/v1/responses)"})));
        assert!(codex_event_rejects_key(
            &json!({"type": "error", "message": "auth error: 401,"})
        ));
    }

    #[test]
    fn a_billing_error_names_the_harness_and_what_was_found() {
        let rejected = r#"{"type":"error","message":"unexpected status 401 Unauthorized: sk-***"}"#;
        let end = started_billing_end("codex", rejected);
        assert_eq!(end, BillingEnd::KeyRefused);
        let error = end.error("codex");
        assert!(
            error.contains("`codex`") && error.contains("refused the domain's key"),
            "{error}"
        );
        assert!(!error.contains("sk-"), "{error}");
        assert_eq!(started_billing_end("codex", ""), BillingEnd::Unheld);
        assert_eq!(
            started_billing_end("claude-code", ""),
            BillingEnd::HandshakeUnanswered
        );
        let answered = format!(
            r#"{{"type":"control_response","response":{{"request_id":"{CLAUDE_BILLING_REQUEST_ID}"}}}}"#
        );
        assert_eq!(
            started_billing_end("claude-code", &answered),
            BillingEnd::AccountOrRoute
        );
        assert!(BillingEnd::NotProven
            .error("codex")
            .contains("`codex` was not run"));
    }

    #[test]
    fn only_an_authored_error_for_its_own_harness_is_kept_outward() {
        for end in BillingEnd::ALL {
            assert!(authored_error("codex", &end.error("codex")));
            assert!(!authored_error("cursor", &end.error("codex")));
        }
        for step in IncompleteCheck::ALL {
            let error = step.error("codex");
            assert!(authored_error("codex", &error));
            assert!(!error.starts_with("billing"), "{error}");
            assert!(error.contains("no billing refusal"), "{error}");
        }
        assert!(!authored_error("codex", "billing"));
        assert!(!authored_error(
            "codex",
            "harness `codex` refused: unexpected status 401 Unauthorized: sk-***"
        ));
    }
}
