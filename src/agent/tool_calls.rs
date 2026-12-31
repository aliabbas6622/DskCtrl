use serde_json::Value;
use std::path::PathBuf;

const MAX_CALLS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    FilesLargest {
        path: PathBuf,
        count: usize,
    },
    FilesFindText {
        path: PathBuf,
        query: String,
    },
    FindxSearch {
        query: String,
    },
    ProcessNames {
        limit: usize,
    },
    UiaSnapshot,
    UiaInvoke {
        control_id: usize,
    },
    UiaSetValue {
        control_id: usize,
        value: String,
    },
    FilesRenamePrefix {
        path: PathBuf,
        prefix: String,
    },
    FilesSortByType {
        path: PathBuf,
    },
    FilesZip {
        source: PathBuf,
        destination: PathBuf,
    },
    OfficeTotals {
        source: PathBuf,
        destination: PathBuf,
    },
    OfficeCopyTable {
        source: PathBuf,
        destination: PathBuf,
    },
    OfficeEditHeading {
        source: PathBuf,
        destination: PathBuf,
        replacement: String,
    },
    OfficeExportPdf {
        source: PathBuf,
        destination: PathBuf,
    },
    WebCatalogSearch {
        fixture: PathBuf,
        query: String,
    },
    WebPrepareForm {
        fixture: PathBuf,
        values: Value,
    },
    WebInspectDownload {
        fixture: PathBuf,
        expected_name: String,
    },
    WebExportPrices {
        source: PathBuf,
        destination: PathBuf,
    },
    BrowserTabs,
    BrowserSnapshot {
        index: usize,
    },
    OpenApp {
        name: String,
    },
    WindowRect,
    PointerClick {
        x: i32,
        y: i32,
        button: String,
    },
    PointerDrag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    DrawStrokes {
        strokes: Vec<Vec<(i32, i32)>>,
    },
    KeyboardType {
        text: String,
    },
    KeyboardKey {
        combo: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionError(pub(crate) String);

impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ActionError {}

impl Action {
    /// File operations that can modify or create files always require an approval step.
    pub(crate) fn requires_approval(&self) -> bool {
        matches!(
            self,
            Self::FilesRenamePrefix { .. }
                | Self::FilesSortByType { .. }
                | Self::FilesZip { .. }
                | Self::OfficeTotals { .. }
                | Self::OfficeCopyTable { .. }
                | Self::OfficeEditHeading { .. }
                | Self::OfficeExportPdf { .. }
                | Self::WebExportPrices { .. }
                | Self::UiaInvoke { .. }
                | Self::UiaSetValue { .. }
        )
    }

    /// Human-readable preview with terminal control characters replaced.
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::FilesLargest { path, count } => format!(
                "List up to {count} largest files in {}",
                clean(&path.display().to_string())
            ),
            Self::FilesFindText { path, query } => format!(
                "Find {} in {}",
                clean(query),
                clean(&path.display().to_string())
            ),
            Self::FindxSearch { query } => {
                format!("Search the local FindX index for {}", clean(query))
            }
            Self::ProcessNames { limit } => {
                format!("List up to {limit} running process names")
            }
            Self::UiaSnapshot => "Read foreground UI control names".to_owned(),
            Self::UiaInvoke { control_id } => {
                format!("Invoke foreground UI control {control_id}")
            }
            Self::UiaSetValue { control_id, value } => {
                format!("Set foreground UI control {control_id} to {}", clean(value))
            }
            Self::FilesRenamePrefix { path, prefix } => format!(
                "Add prefix {} to files in {}",
                clean(prefix),
                clean(&path.display().to_string())
            ),
            Self::FilesSortByType { path } => format!(
                "Sort files in {} by type",
                clean(&path.display().to_string())
            ),
            Self::FilesZip {
                source,
                destination,
            } => format!(
                "Create archive from {} at {}",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string())
            ),
            Self::OfficeTotals {
                source,
                destination,
            } => format!(
                "Calculate CSV totals from {} into new file {}",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string())
            ),
            Self::OfficeCopyTable {
                source,
                destination,
            } => format!(
                "Copy CSV table from {} into new file {}",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string())
            ),
            Self::OfficeEditHeading {
                source,
                destination,
                replacement,
            } => format!(
                "Create text copy of {} at {} with heading {}",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string()),
                clean(replacement)
            ),
            Self::OfficeExportPdf {
                source,
                destination,
            } => format!(
                "Export text from {} to new PDF {}",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string())
            ),
            Self::WebCatalogSearch { fixture, query } => format!(
                "Search local mock catalog {} for {} (no website access)",
                clean(&fixture.display().to_string()),
                clean(query)
            ),
            Self::WebPrepareForm { fixture, values } => format!(
                "Prepare local mock form values in {} (no form submission): {}",
                clean(&fixture.display().to_string()),
                clean(&values.to_string())
            ),
            Self::WebInspectDownload {
                fixture,
                expected_name,
            } => format!(
                "Inspect local fixture {} for expected file name {} (no download)",
                clean(&fixture.display().to_string()),
                clean(expected_name)
            ),
            Self::WebExportPrices {
                source,
                destination,
            } => format!(
                "Create CSV from local mock prices {} at {} (preview and APPLY required)",
                clean(&source.display().to_string()),
                clean(&destination.display().to_string())
            ),
            Self::BrowserTabs => "List open browser tabs".to_owned(),
            Self::BrowserSnapshot { index } => format!("Read browser tab {index}"),
            Self::OpenApp { name } => format!("Open app or site: {}", clean(name)),
            Self::WindowRect => "Read foreground window bounds".to_owned(),
            Self::PointerClick { x, y, button } => {
                format!("Click {button} mouse button at ({x}, {y})")
            }
            Self::PointerDrag { x1, y1, x2, y2 } => {
                format!("Drag mouse from ({x1}, {y1}) to ({x2}, {y2})")
            }
            Self::DrawStrokes { strokes } => {
                format!("Draw {} stroke(s) with mouse", strokes.len())
            }
            Self::KeyboardType { text } => {
                format!("Type {} character(s)", text.chars().count())
            }
            Self::KeyboardKey { combo } => format!("Press key combo {}", clean(combo)),
        }
    }
}

/// Parse `steps` from a Gemini Interactions response. Non-function steps are ignored;
/// every function call must be one of the locally supported tools and have exact args.
pub(crate) fn parse_function_calls(steps: &Value) -> Result<Vec<Action>, ActionError> {
    let steps = steps
        .as_array()
        .ok_or_else(|| ActionError("steps must be an array".into()))?;
    let calls = steps
        .iter()
        .filter(|step| step.get("type").and_then(Value::as_str) == Some("function_call"))
        .collect::<Vec<_>>();
    if calls.len() > MAX_CALLS {
        return Err(ActionError(format!(
            "at most {MAX_CALLS} function calls are allowed"
        )));
    }
    calls.into_iter().map(parse_call).collect()
}

fn parse_call(step: &Value) -> Result<Action, ActionError> {
    let name = step
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ActionError("function_call name must be a string".into()))?;
    let args = step
        .get("arguments")
        .and_then(Value::as_object)
        .ok_or_else(|| ActionError(format!("{name}: arguments must be an object")))?;
    let keys = args.keys().map(String::as_str).collect::<Vec<_>>();
    let path = |key: &str| -> Result<PathBuf, ActionError> {
        Ok(PathBuf::from(string_arg(args, name, key)?))
    };
    let action = match name {
        "files_largest" => {
            exact_keys(&keys, &["path", "count"], name)?;
            let count = uint_arg(args, name, "count")?;
            if count == 0 || count > 100 {
                return Err(ActionError(
                    "files_largest: count must be from 1 to 100".into(),
                ));
            }
            Action::FilesLargest {
                path: path("path")?,
                count,
            }
        }
        "files_find_text" => {
            exact_keys(&keys, &["path", "query"], name)?;
            let query = string_arg(args, name, "query")?;
            if query.is_empty() {
                return Err(ActionError("files_find_text: query cannot be empty".into()));
            }
            Action::FilesFindText {
                path: path("path")?,
                query,
            }
        }
        "findx_search" => {
            exact_keys(&keys, &["query"], name)?;
            let query = string_arg(args, name, "query")?;
            if query.chars().count() > 2_000 {
                return Err(ActionError(
                    "findx_search: query exceeds 2,000 characters".into(),
                ));
            }
            Action::FindxSearch { query }
        }
        "process_names" => {
            exact_keys(&keys, &["limit"], name)?;
            let limit = uint_arg(args, name, "limit")?;
            if limit == 0 || limit > 100 {
                return Err(ActionError(
                    "process_names: limit must be from 1 to 100".into(),
                ));
            }
            Action::ProcessNames { limit }
        }
        "uia_snapshot" => {
            exact_keys(&keys, &[], name)?;
            Action::UiaSnapshot
        }
        "uia_invoke" => {
            exact_keys(&keys, &["control_id"], name)?;
            let control_id = uint_arg(args, name, "control_id")?;
            if control_id == 0 || control_id > 300 {
                return Err(ActionError(
                    "uia_invoke: control_id must be from 1 to 300".into(),
                ));
            }
            Action::UiaInvoke { control_id }
        }
        "uia_set_value" => {
            exact_keys(&keys, &["control_id", "value"], name)?;
            let control_id = uint_arg(args, name, "control_id")?;
            if control_id == 0 || control_id > 300 {
                return Err(ActionError(
                    "uia_set_value: control_id must be from 1 to 300".into(),
                ));
            }
            let value = string_arg(args, name, "value")?;
            if value.chars().count() > 2_000 {
                return Err(ActionError(
                    "uia_set_value: value exceeds 2,000 characters".into(),
                ));
            }
            Action::UiaSetValue { control_id, value }
        }
        "files_rename_prefix" => {
            exact_keys(&keys, &["path", "prefix"], name)?;
            let prefix = string_arg(args, name, "prefix")?;
            if prefix.is_empty() {
                return Err(ActionError(
                    "files_rename_prefix: prefix cannot be empty".into(),
                ));
            }
            Action::FilesRenamePrefix {
                path: path("path")?,
                prefix,
            }
        }
        "files_sort_by_type" => {
            exact_keys(&keys, &["path"], name)?;
            Action::FilesSortByType {
                path: path("path")?,
            }
        }
        "files_zip" => {
            exact_keys(&keys, &["source", "destination"], name)?;
            Action::FilesZip {
                source: path("source")?,
                destination: path("destination")?,
            }
        }
        "office_csv_totals" => {
            exact_keys(&keys, &["source", "destination"], name)?;
            Action::OfficeTotals {
                source: path("source")?,
                destination: path("destination")?,
            }
        }
        "office_csv_copy_table" => {
            exact_keys(&keys, &["source", "destination"], name)?;
            Action::OfficeCopyTable {
                source: path("source")?,
                destination: path("destination")?,
            }
        }
        "office_edit_heading" => {
            exact_keys(&keys, &["source", "destination", "replacement"], name)?;
            let replacement = string_arg(args, name, "replacement")?;
            if replacement.chars().count() > 500 || replacement.chars().any(char::is_control) {
                return Err(ActionError(
                    "office_edit_heading: replacement must be at most 500 printable characters"
                        .into(),
                ));
            }
            Action::OfficeEditHeading {
                source: path("source")?,
                destination: path("destination")?,
                replacement,
            }
        }
        "office_export_text_pdf" => {
            exact_keys(&keys, &["source", "destination"], name)?;
            Action::OfficeExportPdf {
                source: path("source")?,
                destination: path("destination")?,
            }
        }
        "web_mock_catalog_search" => {
            exact_keys(&keys, &["fixture", "query"], name)?;
            let query = string_arg(args, name, "query")?;
            if query.chars().count() > 1_000 {
                return Err(ActionError(
                    "web_mock_catalog_search: query exceeds 1,000 characters".into(),
                ));
            }
            Action::WebCatalogSearch {
                fixture: path("fixture")?,
                query,
            }
        }
        "web_mock_prepare_form" => {
            exact_keys(&keys, &["fixture", "values"], name)?;
            let values = args
                .get("values")
                .cloned()
                .ok_or_else(|| ActionError("web_mock_prepare_form: missing values".into()))?;
            let Some(object) = values.as_object() else {
                return Err(ActionError(
                    "web_mock_prepare_form: values must be a JSON object".into(),
                ));
            };
            if object.is_empty() || object.len() > 32 || values.to_string().len() > 8_192 {
                return Err(ActionError(
                    "web_mock_prepare_form: values must contain 1 to 32 fields and fit within 8 KB"
                        .into(),
                ));
            }
            Action::WebPrepareForm {
                fixture: path("fixture")?,
                values,
            }
        }
        "web_mock_inspect_download" => {
            exact_keys(&keys, &["fixture", "expected_name"], name)?;
            let expected_name = string_arg(args, name, "expected_name")?;
            if expected_name.chars().count() > 255 {
                return Err(ActionError(
                    "web_mock_inspect_download: expected_name exceeds 255 characters".into(),
                ));
            }
            Action::WebInspectDownload {
                fixture: path("fixture")?,
                expected_name,
            }
        }
        "web_mock_export_prices" => {
            exact_keys(&keys, &["source", "destination"], name)?;
            Action::WebExportPrices {
                source: path("source")?,
                destination: path("destination")?,
            }
        }
        "browser_tabs" => {
            exact_keys(&keys, &[], name)?;
            Action::BrowserTabs
        }
        "browser_snapshot" => {
            exact_keys(&keys, &["index"], name)?;
            Action::BrowserSnapshot {
                index: uint_arg(args, name, "index")?,
            }
        }
        "open_app" => {
            exact_keys(&keys, &["name"], name)?;
            let target = string_arg(args, name, "name")?;
            if target.chars().count() > 200 || target.chars().any(char::is_control) {
                return Err(ActionError(
                    "open_app: name must be at most 200 printable characters".into(),
                ));
            }
            Action::OpenApp { name: target }
        }
        "window_rect" => {
            exact_keys(&keys, &[], name)?;
            Action::WindowRect
        }
        "pointer_click" => {
            exact_keys(&keys, &["x", "y", "button"], name)?;
            Action::PointerClick {
                x: int_arg(args, name, "x")?,
                y: int_arg(args, name, "y")?,
                button: string_arg(args, name, "button")?,
            }
        }
        "pointer_drag" => {
            exact_keys(&keys, &["x1", "y1", "x2", "y2"], name)?;
            Action::PointerDrag {
                x1: int_arg(args, name, "x1")?,
                y1: int_arg(args, name, "y1")?,
                x2: int_arg(args, name, "x2")?,
                y2: int_arg(args, name, "y2")?,
            }
        }
        "draw_strokes" => {
            exact_keys(&keys, &["strokes"], name)?;
            let raw = args
                .get("strokes")
                .and_then(Value::as_array)
                .ok_or_else(|| ActionError("draw_strokes: strokes must be an array".into()))?;
            let mut strokes = Vec::with_capacity(raw.len());
            for stroke in raw {
                let pts = stroke.as_array().ok_or_else(|| {
                    ActionError("draw_strokes: each stroke must be an array of [x, y]".into())
                })?;
                let mut parsed_pts = Vec::with_capacity(pts.len());
                for pt in pts {
                    let pair = pt.as_array().ok_or_else(|| {
                        ActionError("draw_strokes: each point must be [x, y]".into())
                    })?;
                    if pair.len() != 2 {
                        return Err(ActionError(
                            "draw_strokes: each point must have exactly 2 integers".into(),
                        ));
                    }
                    let x = pair[0]
                        .as_i64()
                        .and_then(|v| i32::try_from(v).ok())
                        .ok_or_else(|| ActionError("draw_strokes: x must be an integer".into()))?;
                    let y = pair[1]
                        .as_i64()
                        .and_then(|v| i32::try_from(v).ok())
                        .ok_or_else(|| ActionError("draw_strokes: y must be an integer".into()))?;
                    parsed_pts.push((x, y));
                }
                strokes.push(parsed_pts);
            }
            Action::DrawStrokes { strokes }
        }
        "keyboard_type" => {
            exact_keys(&keys, &["text"], name)?;
            Action::KeyboardType {
                text: string_arg(args, name, "text")?,
            }
        }
        "keyboard_key" => {
            exact_keys(&keys, &["combo"], name)?;
            Action::KeyboardKey {
                combo: string_arg(args, name, "combo")?,
            }
        }
        _ => return Err(ActionError(format!("unsupported function call: {name}"))),
    };
    Ok(action)
}

fn exact_keys(actual: &[&str], expected: &[&str], name: &str) -> Result<(), ActionError> {
    if actual.len() != expected.len() || expected.iter().any(|key| !actual.contains(key)) {
        return Err(ActionError(format!(
            "{name}: expected arguments [{}]",
            expected.join(", ")
        )));
    }
    Ok(())
}

fn string_arg(
    args: &serde_json::Map<String, Value>,
    name: &str,
    key: &str,
) -> Result<String, ActionError> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ActionError(format!("{name}: {key} must be a string")))?;
    if value.trim().is_empty() {
        return Err(ActionError(format!("{name}: {key} cannot be empty")));
    }
    Ok(value.to_owned())
}

fn uint_arg(
    args: &serde_json::Map<String, Value>,
    name: &str,
    key: &str,
) -> Result<usize, ActionError> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| ActionError(format!("{name}: {key} must be a non-negative integer")))
}

fn int_arg(
    args: &serde_json::Map<String, Value>,
    name: &str,
    key: &str,
) -> Result<i32, ActionError> {
    args.get(key)
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| ActionError(format!("{name}: {key} must be an integer")))
}

fn clean(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_calls_and_marks_mutations() {
        let parsed = parse_function_calls(&json!([
            {"type":"function_call","name":"files_largest","arguments":{"path":"C:/data","count":5}},
            {"type":"function_call","name":"files_zip","arguments":{"source":"C:/data","destination":"C:/data.zip"}}
        ])).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(!parsed[0].requires_approval());
        assert!(parsed[1].requires_approval());
        assert!(
            parse_function_calls(
                &json!([{"type":"function_call","name":"browser_tabs","arguments":{"x":1}}])
            )
            .is_err()
        );
    }
}
