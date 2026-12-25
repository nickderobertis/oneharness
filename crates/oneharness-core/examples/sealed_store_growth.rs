//! The measurement behind `budgets.yaml`: the bytes a domain's store grows by
//! when a fixed live area is sealed, by one run and by a second unchanged one.
//!
//! `sealed_store_growth first-run|unchanged-run` writes one figure to the
//! result file onebudgetspec names.
use oneharness_core::domain::config::DomainDeclaration;
use oneharness_core::io::confidentiality::Domain;
use oneharness_core::io::scratch::ScratchDir;
use std::error::Error;
use std::path::Path;

/// The live area's files, under its `work`: a binary one, a text one and an
/// empty one. `budgets.yaml` derives its thresholds from these names and sizes.
fn fixture() -> [(&'static str, Vec<u8>); 3] {
    let binary = (0..65_536u32).map(|at| (at.wrapping_mul(2_654_435_761) >> 24) as u8);
    let text = "a line of the notes a sealed run\n".bytes().cycle();
    [
        ("blob.bin", binary.collect()),
        ("notes.txt", text.take(32_768).collect()),
        ("empty", Vec::new()),
    ]
}

/// The bytes of every file under `root` but its plaintext live areas.
fn stored_bytes(root: &Path) -> std::io::Result<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if entry.file_name() != "live" {
                total += stored_bytes(&entry.path())?;
            }
        } else {
            total += entry.metadata()?.len();
        }
    }
    Ok(total)
}

fn main() -> Result<(), Box<dyn Error>> {
    let run = std::env::args().nth(1).unwrap_or_default();
    if !["first-run", "unchanged-run"].contains(&run.as_str()) {
        return Err(format!("`{run}` is not `first-run` or `unchanged-run`").into());
    }
    let result = std::env::var_os("ONEBUDGETSPEC_RESULT")
        .ok_or("ONEBUDGETSPEC_RESULT is unset; run this through `onebudgetspec check`")?;

    let scratch = ScratchDir::new("sealed-store-growth")?;
    let declaration: DomainDeclaration = serde_json::from_value(serde_json::json!({
        "root": scratch.join("sealed"),
        "key": {"file": scratch.join("key")},
    }))?;
    let domain = Domain::new("budget".into(), declaration)?;
    domain.init()?;
    let live = domain.open_live("fixture")?;
    for (name, bytes) in fixture() {
        std::fs::write(live.work_dir().join(name), bytes)?;
    }
    let empty = stored_bytes(domain.root())?;
    domain.seal_live(&live, &"budget:history/first".parse()?)?;
    let first = stored_bytes(domain.root())?;
    domain.seal_live(&live, &"budget:history/second".parse()?)?;
    let second = stored_bytes(domain.root())?;
    live.close()?;

    let value = if run == "first-run" {
        first - empty
    } else {
        second - first
    };
    let area: usize = fixture().iter().map(|(_, bytes)| bytes.len()).sum();
    let detail = format!("the store grew {value} bytes for a live area of {area}");
    let report = serde_json::json!({"value": value, "detail": detail});
    std::fs::write(result, report.to_string())?;
    Ok(())
}
