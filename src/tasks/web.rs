//! Local mock-web helpers. These functions only read fixture files; they never
//! open a URL, start a server, submit a form, or contact a network service.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

const MAX_FIXTURE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_QUERY_CHARS: usize = 1_000;
const MAX_FIELD_CHARS: usize = 2_000;
const MAX_CSV_BYTES: usize = 256 * 1024;

/// Return the unique catalog record whose text contains every query word.
/// Catalog data is expected as an array or an object with an `items` array.
pub(crate) fn search_local_catalog(path: &Path, query: &str) -> Result<Value> {
    let query = query.trim();
    ensure!(!query.is_empty(), "catalog query cannot be empty");
    ensure!(
        query.chars().count() <= MAX_QUERY_CHARS,
        "catalog query is too long"
    );
    let data = read_fixture(path)?;
    let root: Value = serde_json::from_slice(&data).context("parse local mock catalog JSON")?;
    let items = root
        .as_array()
        .or_else(|| root.get("items").and_then(Value::as_array))
        .context("mock catalog must be an array or contain an items array")?;
    let words = query
        .split_whitespace()
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>();
    let mut matches = items.iter().filter(|item| {
        let haystack = searchable_text(item).to_lowercase();
        words.iter().all(|word| haystack.contains(word))
    });
    let Some(found) = matches.next() else {
        bail!("no local mock catalog record matches {query:?}");
    };
    ensure!(
        matches.next().is_none(),
        "more than one local mock catalog record matches {query:?}; use a more specific phrase"
    );
    Ok(found.clone())
}

/// Validate a proposed field map against a local form fixture and return the
/// prepared values. This never writes or submits anything.
pub(crate) fn prepare_local_form(path: &Path, requested: &Map<String, Value>) -> Result<Value> {
    ensure!(!requested.is_empty(), "no form fields were supplied");
    let data = read_fixture(path)?;
    let root: Value = serde_json::from_slice(&data).context("parse local mock form JSON")?;
    let available = root
        .get("fields")
        .and_then(Value::as_object)
        .context("mock form must contain a fields object")?;
    let mut prepared = Map::new();
    for (name, value) in requested {
        ensure!(
            name.chars().count() <= 128,
            "form field name exceeds 128 characters"
        );
        let original = available
            .get(name)
            .with_context(|| format!("field {name:?} is not present in the local mock form"))?;
        ensure!(
            original.is_string(),
            "mock form field {name:?} is not a text field"
        );
        let text = value
            .as_str()
            .with_context(|| format!("value for mock form field {name:?} must be text"))?;
        ensure!(
            text.chars().count() <= MAX_FIELD_CHARS,
            "value for mock form field {name:?} exceeds {MAX_FIELD_CHARS} characters"
        );
        prepared.insert(name.clone(), Value::String(text.to_owned()));
    }
    Ok(Value::Object(prepared))
}

/// Describe bytes already present in a local fixture directory. The expected
/// basename must match exactly; no network download or file copy is performed.
pub(crate) fn describe_local_download(path: &Path, expected_name: &str) -> Result<String> {
    let path = path
        .canonicalize()
        .with_context(|| format!("resolve local fixture file {}", path.display()))?;
    reject_unc_path(&path)?;
    ensure!(
        !expected_name.is_empty()
            && !expected_name.contains(['/', '\\', ':'])
            && expected_name != "."
            && expected_name != ".."
            && !expected_name.chars().any(char::is_control),
        "expected download name must be a plain file name"
    );
    let metadata = fs::metadata(&path)
        .with_context(|| format!("read local fixture file metadata at {}", path.display()))?;
    ensure!(metadata.is_file(), "local download fixture must be a file");
    ensure!(
        metadata.len() <= MAX_FIXTURE_BYTES,
        "local download fixture exceeds {MAX_FIXTURE_BYTES} bytes"
    );
    let actual_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("local download fixture has no valid UTF-8 file name")?;
    ensure!(
        actual_name == expected_name,
        "local fixture name {actual_name:?} does not match requested {expected_name:?}"
    );
    Ok(format!(
        "Local fixture download: {actual_name} ({} bytes) at {}. No network request was made.",
        metadata.len(),
        path.display()
    ))
}

/// Convert a local mock price JSON file into a new CSV. The fixture shape is
/// `{ "products": [{ "name": ..., "currency": ..., "price_minor": ... }] }`.
/// The destination is previewed and a local exact APPLY prompt is required.
pub(crate) fn collect_local_prices_csv(source: &Path, destination: &Path) -> Result<()> {
    reject_unc_path(destination)?;
    let data = read_fixture(source)?;
    let root: Value = serde_json::from_slice(&data).context("parse local mock prices JSON")?;
    let products = root
        .get("products")
        .and_then(Value::as_array)
        .context("mock prices must contain a products array")?;
    ensure!(!products.is_empty(), "mock prices contain no products");

    let mut csv = String::from("name,currency,price_minor\n");
    for (index, product) in products.iter().enumerate() {
        let name = product
            .get("name")
            .and_then(Value::as_str)
            .with_context(|| format!("product {index} is missing a text name"))?;
        let currency = product
            .get("currency")
            .and_then(Value::as_str)
            .with_context(|| format!("product {index} is missing a text currency"))?;
        let price = product
            .get("price_minor")
            .and_then(Value::as_u64)
            .with_context(|| format!("product {index} needs a non-negative integer price_minor"))?;
        ensure!(
            !name.trim().is_empty()
                && name.chars().count() <= MAX_FIELD_CHARS
                && !name.chars().any(char::is_control)
                && !name
                    .trim_start()
                    .chars()
                    .next()
                    .is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@'))
                && currency.len() <= 12
                && currency.chars().all(|ch| ch.is_ascii_alphanumeric()),
            "product {index} has an invalid name or currency; names must not contain control characters or start with =, +, -, or @"
        );
        csv.push_str(&csv_cell(name));
        csv.push(',');
        csv.push_str(&csv_cell(currency));
        csv.push(',');
        csv.push_str(&price.to_string());
        csv.push('\n');
        ensure!(
            csv.len() <= MAX_CSV_BYTES,
            "generated price CSV is too large"
        );
    }

    let destination = destination
        .canonicalize_parent()
        .with_context(|| format!("resolve output parent for {}", destination.display()))?;
    reject_unc_path(&destination)?;
    ensure!(
        !destination.exists(),
        "refusing to overwrite existing output {}",
        destination.display()
    );
    println!(
        "Write {} price row(s) to {}?",
        products.len(),
        safe_path(&destination)
    );
    let preview = format!("Create price CSV: {}\n\n{csv}", destination.display());
    if let Some(approved) = crate::island::gui_confirm("Confirm CSV creation", &preview)? {
        ensure!(approved, "price CSV creation was not approved");
    } else {
        print!(
            "Preview ({} bytes):\n{}Type APPLY to create this file: ",
            csv.len(),
            csv
        );
        io::stdout().flush()?;
        let mut approval = String::new();
        io::stdin().read_line(&mut approval)?;
        ensure!(
            approval.trim() == "APPLY",
            "price CSV creation was not approved"
        );
    }

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .with_context(|| format!("create new price CSV {}", destination.display()))?;
    file.write_all(csv.as_bytes())?;
    file.sync_all()?;
    println!("Created {}", destination.display());
    Ok(())
}

fn read_fixture(path: &Path) -> Result<Vec<u8>> {
    let local_path = path
        .canonicalize()
        .with_context(|| format!("resolve local fixture {}", path.display()))?;
    reject_unc_path(&local_path)?;
    let metadata = fs::metadata(&local_path)
        .with_context(|| format!("read local fixture metadata at {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "mock fixture path must be a regular file"
    );
    ensure!(
        metadata.len() <= MAX_FIXTURE_BYTES,
        "mock fixture exceeds {MAX_FIXTURE_BYTES} bytes"
    );
    fs::read(&local_path).with_context(|| format!("read local fixture {}", path.display()))
}

fn reject_unc_path(path: &Path) -> Result<()> {
    let raw = path.as_os_str().to_string_lossy();
    ensure!(
        !raw.starts_with(r"\\") && !raw.starts_with("//"),
        "mock web helpers only accept local paths; UNC/network paths are refused"
    );
    Ok(())
}

fn searchable_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(searchable_text)
            .collect::<Vec<_>>()
            .join(" "),
        Value::Object(object) => object
            .values()
            .map(searchable_text)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn safe_path(path: &Path) -> String {
    path.display()
        .to_string()
        .chars()
        .map(|ch| if ch.is_control() { '\u{fffd}' } else { ch })
        .collect()
}

trait CanonicalizeParent {
    fn canonicalize_parent(&self) -> Result<std::path::PathBuf>;
}

impl CanonicalizeParent for Path {
    fn canonicalize_parent(&self) -> Result<std::path::PathBuf> {
        let parent = self.parent().context("destination has no parent folder")?;
        let parent = parent
            .canonicalize()
            .with_context(|| format!("open destination parent {}", parent.display()))?;
        let name = self
            .file_name()
            .context("destination must end in a file name")?;
        Ok(parent.join(name))
    }
}
