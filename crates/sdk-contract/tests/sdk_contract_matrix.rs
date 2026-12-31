use oneharness_core::domain::history::{HistoryLine, HistoryRecord, HistoryStreamEnvelope};
use oneharness_core::domain::sdk::{
    HistoryListOptions, HistoryLookup, HistoryWatchOptions, RunOptions,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
struct Matrix {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    root: String,
    accepted: bool,
    value: Value,
}

fn accepts(case: &Case) -> bool {
    match case.root.as_str() {
        "run_options" => serde_json::from_value::<RunOptions>(case.value.clone()).is_ok(),
        "history_lookup" => serde_json::from_value::<HistoryLookup>(case.value.clone()).is_ok(),
        "history_list_options" => {
            serde_json::from_value::<HistoryListOptions>(case.value.clone()).is_ok()
        }
        "history_watch_options" => {
            serde_json::from_value::<HistoryWatchOptions>(case.value.clone()).is_ok()
        }
        "run_stream_envelope" => serde_json::from_value::<
            oneharness_core::domain::report::RunStreamEnvelope,
        >(case.value.clone())
        .is_ok(),
        "history_line" => serde_json::from_value::<HistoryLine>(case.value.clone()).is_ok(),
        "history_record" => serde_json::from_value::<HistoryRecord>(case.value.clone()).is_ok(),
        "history_stream_envelope" => {
            serde_json::from_str::<HistoryStreamEnvelope>(&case.value.to_string()).is_ok()
        }
        "domain_audit" => serde_json::from_value::<
            Vec<oneharness_core::io::confidentiality::AuditRecord>,
        >(case.value.clone())
        .is_ok(),
        "export_verdict" => serde_json::from_value::<
            oneharness_core::io::confidentiality::ExportVerdict,
        >(case.value.clone())
        .is_ok(),
        "domain_export_options" => serde_json::from_value::<
            oneharness_core::domain::sdk::DomainExportOptions,
        >(case.value.clone())
        .is_ok(),
        root => panic!("unknown SDK fixture root {root}"),
    }
}

fn matrix() -> Matrix {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/sdk-contract-matrix.json"
    ))
    .expect("shared SDK contract matrix must be valid JSON")
}

#[test]
fn rust_contracts_match_the_shared_sdk_acceptance_matrix() {
    let matrix = matrix();
    assert!(!matrix.cases.is_empty(), "matrix must collect cases");
    for case in &matrix.cases {
        assert_eq!(
            accepts(case),
            case.accepted,
            "shared SDK contract case `{}` disagrees with Rust: {}",
            case.name,
            case.value
        );
    }
}

/// The multibyte label case only tells the three languages apart while it is long
/// enough that a byte count and a UTF-16 code-unit count both overshoot the limit
/// the contract states in characters. Shortening it would leave every validator
/// agreeing for the wrong reason, so assert the probe is still a probe.
#[test]
fn the_multibyte_label_fixture_probes_every_length_unit() {
    const LABEL_VALUE_MAX: usize = 256;
    let matrix = matrix();
    let case = matrix
        .cases
        .iter()
        .find(|case| case.name == "run multibyte label value within the character limit")
        .expect("the multibyte label case must stay in the shared matrix");
    let value = case.value["historyLabels"]["graph"]
        .as_str()
        .expect("the multibyte label case carries a string value");

    assert!(
        value.chars().count() <= LABEL_VALUE_MAX,
        "the contract counts characters, so this case must be accepted"
    );
    assert!(
        value.len() > LABEL_VALUE_MAX,
        "must overshoot when miscounted in UTF-8 bytes, as Rust once did"
    );
    assert!(
        value.chars().map(char::len_utf16).sum::<usize>() > LABEL_VALUE_MAX,
        "must overshoot when miscounted in UTF-16 code units, as Zod's `.max()` does"
    );
}

#[test]
fn opening_lines_round_trip_the_checked_in_wire_goldens() {
    for case in matrix().cases.into_iter().filter(|case| {
        case.accepted
            && ["run-started", "codex-reindex"]
                .iter()
                .any(|kind| case.value["type"] == *kind)
    }) {
        let serialized = match case.root.as_str() {
            "history_line" => serde_json::to_value(
                serde_json::from_value::<HistoryLine>(case.value.clone()).unwrap(),
            )
            .unwrap(),
            "run_stream_envelope" => serde_json::to_value(
                serde_json::from_value::<oneharness_core::domain::report::RunStreamEnvelope>(
                    case.value.clone(),
                )
                .unwrap(),
            )
            .unwrap(),
            _ => panic!("opening golden has an unknown root"),
        };
        assert_eq!(serialized, case.value, "{}", case.name);
    }
}

// Non-UTF-8 paths cannot cross the JSON boundary; exercise the public constructor
// that validates the native store path before it becomes a RunBegun location.
#[cfg(unix)]
#[test]
fn opening_location_refuses_a_non_utf8_native_root() {
    use oneharness_core::domain::history::AbsoluteHistoryDir;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;

    assert!(AbsoluteHistoryDir::try_from(PathBuf::from("/history")).is_ok());
    let invalid = PathBuf::from(OsString::from_vec(b"/history/\xff".to_vec()));
    assert!(AbsoluteHistoryDir::try_from(invalid).is_err());
}
