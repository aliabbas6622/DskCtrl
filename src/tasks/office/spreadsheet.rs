use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const MAX_INPUT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ROWS: usize = 50_000;
const MAX_COLUMNS: usize = 64;
const MAX_FIELD_CHARS: usize = 4_000;
const PREVIEW_LINES: usize = 20;

#[derive(Clone, Debug)]
pub(crate) enum OfficeSpreadsheetTask {
    /// Append auditable category and grand total rows to a cents-based CSV.
    Totals {
        source: PathBuf,
        destination: PathBuf,
    },
    /// Copy a CSV table exactly into a new CSV file.
    CopyTable {
        source: PathBuf,
        destination: PathBuf,
    },
}

pub(crate) fn run(task: OfficeSpreadsheetTask) -> Result<()> {
    match task {
        OfficeSpreadsheetTask::Totals {
            source,
            destination,
        } => spreadsheet_totals(&source, &destination),
        OfficeSpreadsheetTask::CopyTable {
            source,
            destination,
        } => copy_table(&source, &destination),
    }
}

fn spreadsheet_totals(source: &Path, destination: &Path) -> Result<()> {
    let rows = read_csv(source)?;
    ensure!(
        rows.len() >= 2,
        "totals source must contain a header and at least one data row"
    );
    ensure!(
        rows[0].len() == 3
            && rows[0][0] == "category"
            && rows[0][1] == "item"
            && rows[0][2] == "amount_cents",
        "totals source header must be category,item,amount_cents"
    );

    let mut totals = std::collections::BTreeMap::<String, i64>::new();
    let mut details = Vec::with_capacity(rows.len().saturating_sub(1));
    let mut grand_total = 0i64;
    for (index, row) in rows.iter().enumerate().skip(1) {
        ensure!(
            row.len() == 3,
            "row {} must have exactly 3 columns",
            index + 1
        );
        let category = row[0].trim();
        ensure!(
            !category.is_empty(),
            "row {} has an empty category",
            index + 1
        );
        let item = row[1].trim();
        ensure!(!item.is_empty(), "row {} has an empty item", index + 1);
        let amount = row[2]
            .trim()
            .parse::<i64>()
            .with_context(|| format!("row {} amount_cents must be an integer", index + 1))?;
        ensure!(
            amount >= 0,
            "row {} amount_cents cannot be negative",
            index + 1
        );
        let total = totals.entry(category.to_owned()).or_default();
        *total = total
            .checked_add(amount)
            .context("category total overflowed")?;
        grand_total = grand_total
            .checked_add(amount)
            .context("grand total overflowed")?;
        details.push([category.to_owned(), item.to_owned(), amount.to_string()]);
    }

    let mut output_rows = vec![vec![
        "record_type".to_owned(),
        "category".to_owned(),
        "item".to_owned(),
        "amount_cents".to_owned(),
    ]];
    for detail in details {
        output_rows.push(vec![
            "detail".into(),
            detail[0].clone(),
            detail[1].clone(),
            detail[2].clone(),
        ]);
    }
    for (category, total) in totals {
        output_rows.push(vec![
            "category_total".into(),
            category,
            String::new(),
            total.to_string(),
        ]);
    }
    output_rows.push(vec![
        "grand_total".into(),
        String::new(),
        String::new(),
        grand_total.to_string(),
    ]);
    let rendered = render_csv(&output_rows);
    approve_and_write(source, destination, &rendered, output_rows.len())
}

fn copy_table(source: &Path, destination: &Path) -> Result<()> {
    let rows = read_csv(source)?;
    ensure!(!rows.is_empty(), "table source is empty");
    let columns = rows[0].len();
    ensure!(columns > 0, "table header is empty");
    ensure!(
        rows.iter().all(|row| row.len() == columns),
        "every table row must have the same number of columns as the header"
    );
    let rendered = render_csv(&rows);
    approve_and_write(source, destination, &rendered, rows.len())
}

fn read_csv(path: &Path) -> Result<Vec<Vec<String>>> {
    let metadata =
        fs::metadata(path).with_context(|| format!("inspect source {}", path.display()))?;
    ensure!(metadata.is_file(), "source must be a regular file");
    ensure!(
        metadata.len() <= MAX_INPUT_BYTES,
        "CSV source exceeds 5 MiB"
    );
    let bytes = fs::read(path).with_context(|| format!("read source {}", path.display()))?;
    let text = std::str::from_utf8(&bytes).context("CSV source must be UTF-8")?;
    let mut rows = Vec::new();
    let mut current = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut after_quote = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => {
                    quoted = false;
                    after_quote = true;
                }
                '\n' | '\r' => bail!("multiline quoted CSV fields are not supported"),
                _ => field.push(ch),
            }
            continue;
        }

        if after_quote && !matches!(ch, ',' | '\n' | '\r') {
            bail!("unexpected character after a closing CSV quote");
        }
        match ch {
            '"' if field.is_empty() && !after_quote => quoted = true,
            '"' => bail!("quote inside an unquoted CSV field"),
            ',' => {
                push_field(&mut current, &mut field)?;
                after_quote = false;
            }
            '\n' => {
                push_field(&mut current, &mut field)?;
                push_row(&mut rows, &mut current)?;
                after_quote = false;
            }
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
                push_field(&mut current, &mut field)?;
                push_row(&mut rows, &mut current)?;
                after_quote = false;
            }
            '\r' => bail!("bare carriage return in CSV source"),
            _ => {
                field.push(ch);
                ensure!(
                    field.chars().count() <= MAX_FIELD_CHARS,
                    "CSV field exceeds 4,000 characters"
                );
            }
        }
    }
    ensure!(!quoted, "CSV source has an unterminated quoted field");
    if !field.is_empty() || !current.is_empty() || after_quote {
        push_field(&mut current, &mut field)?;
        push_row(&mut rows, &mut current)?;
    }
    ensure!(!rows.is_empty(), "CSV source is empty");
    Ok(rows)
}

fn push_field(row: &mut Vec<String>, field: &mut String) -> Result<()> {
    ensure!(
        row.len() < MAX_COLUMNS,
        "CSV row exceeds {MAX_COLUMNS} columns"
    );
    row.push(std::mem::take(field));
    Ok(())
}

fn push_row(rows: &mut Vec<Vec<String>>, row: &mut Vec<String>) -> Result<()> {
    if row.iter().all(String::is_empty) {
        row.clear();
        return Ok(());
    }
    ensure!(rows.len() < MAX_ROWS, "CSV source exceeds {MAX_ROWS} rows");
    rows.push(std::mem::take(row));
    Ok(())
}

fn render_csv(rows: &[Vec<String>]) -> String {
    let mut output = String::new();
    for row in rows {
        for (index, field) in row.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            if field
                .chars()
                .any(|ch| matches!(ch, ',' | '"' | '\n' | '\r'))
            {
                output.push('"');
                output.push_str(&field.replace('"', "\"\""));
                output.push('"');
            } else {
                output.push_str(field);
            }
        }
        output.push('\n');
    }
    output
}

fn approve_and_write(source: &Path, destination: &Path, rendered: &str, rows: usize) -> Result<()> {
    let source_abs = source
        .canonicalize()
        .with_context(|| format!("resolve source {}", source.display()))?;
    let destination_abs = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        std::env::current_dir()?.join(destination)
    };
    ensure!(
        source_abs != destination_abs,
        "output must be a different path from the source"
    );
    ensure!(
        destination_abs
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv")),
        "output path must use the .csv extension"
    );
    let parent = destination_abs
        .parent()
        .context("output path has no parent directory")?;
    ensure!(parent.is_dir(), "output parent folder does not exist");
    ensure!(
        !destination_abs.exists(),
        "refusing to overwrite existing output {}",
        destination_abs.display()
    );
    println!(
        "Office CSV preview: {} row(s), {} bytes\nSource: {}\nDestination: {}\nPreview:",
        rows,
        rendered.len(),
        terminal_safe(&source_abs.display().to_string()),
        terminal_safe(&destination_abs.display().to_string())
    );
    for line in rendered.lines().take(PREVIEW_LINES) {
        println!("{}", terminal_safe(line));
    }
    if rendered.lines().count() > PREVIEW_LINES {
        println!("... preview truncated");
    }
    let preview = format!(
        "Create office CSV\nSource: {}\nDestination: {}\nRows: {rows}\n\n{rendered}",
        source_abs.display(),
        destination_abs.display()
    );
    if let Some(approved) = crate::island::gui_confirm("Confirm office CSV", &preview)? {
        ensure!(approved, "office CSV operation cancelled");
    } else {
        print!("Type APPLY to create this CSV (anything else cancels): ");
        io::stdout().flush()?;
        let mut response = String::new();
        io::stdin().read_line(&mut response)?;
        ensure!(response.trim() == "APPLY", "office CSV operation cancelled");
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination_abs)
        .with_context(|| {
            format!(
                "create new output {} without overwriting",
                destination_abs.display()
            )
        })?;
    if let Err(error) = file
        .write_all(rendered.as_bytes())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(&destination_abs);
        return Err(error).with_context(|| format!("write output {}", destination_abs.display()));
    }
    println!(
        "Created {}",
        terminal_safe(&destination_abs.display().to_string())
    );
    Ok(())
}

fn terminal_safe(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}
