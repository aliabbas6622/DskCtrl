//! Safe local helpers for synthetic text-document and PDF evaluation tasks.
//!
//! These operations accept only explicit source and destination paths. They
//! preserve the source and create a new destination without clobbering files.

use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_HEADING_CHARS: usize = 500;
const PDF_LINES_PER_PAGE: usize = 48;
const PDF_WRAP_CHARS: usize = 80;

/// Write a new plain-text copy with its first Markdown-style heading changed.
/// All remaining lines are copied byte-for-byte after UTF-8 decoding.
pub(crate) fn edit_first_heading(
    source: &Path,
    destination: &Path,
    replacement: &str,
) -> Result<()> {
    ensure!(
        !replacement.trim().is_empty()
            && replacement.chars().count() <= MAX_HEADING_CHARS
            && !replacement.chars().any(char::is_control),
        "replacement heading must be 1 to {MAX_HEADING_CHARS} printable characters"
    );
    let source_path = checked_source(source)?;
    let output_path = checked_destination(destination, &source_path)?;
    ensure!(
        output_path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt")),
        "plain-text heading output must use a .txt extension"
    );
    let original = fs::read_to_string(&source_path)
        .with_context(|| format!("read UTF-8 document {}", source_path.display()))?;
    let mut lines = original
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let heading_index = lines
        .iter()
        .position(|line| line.trim_start().starts_with('#'))
        .context("document does not contain a Markdown-style heading")?;
    let old_heading = lines[heading_index].trim_end_matches(['\r', '\n']);
    let prefix_len = old_heading.chars().take_while(|ch| *ch == '#').count();
    ensure!(prefix_len > 0, "first heading is malformed");
    let newline = if lines[heading_index].ends_with("\r\n") {
        "\r\n"
    } else if lines[heading_index].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let replacement_line = format!(
        "{} {}{}",
        "#".repeat(prefix_len),
        replacement.trim(),
        newline
    );
    println!(
        "Document heading edit preview:\nSource: {}\nNew copy: {}\nHeading: {} -> {}",
        source_path.display(),
        output_path.display(),
        clean(old_heading),
        clean(replacement.trim())
    );
    require_apply(&format!(
        "Edit document heading\nSource: {}\nNew copy: {}\nHeading: {} -> {}",
        source_path.display(),
        output_path.display(),
        old_heading,
        replacement.trim()
    ))?;
    lines[heading_index] = replacement_line;
    let output = lines.join("");
    write_new(&output_path, output.as_bytes())
}

/// Extract readable text from a small HTML or UTF-8 text file and write a
/// minimal valid text-only PDF at a new, non-existing destination.
pub(crate) fn export_text_pdf(source: &Path, destination: &Path) -> Result<()> {
    let source_path = checked_source(source)?;
    let output_path = checked_destination(destination, &source_path)?;
    ensure!(
        output_path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf")),
        "PDF output must use a .pdf extension"
    );
    let source_text = fs::read_to_string(&source_path)
        .with_context(|| format!("read UTF-8 document {}", source_path.display()))?;
    let text = if source_text.contains('<') && source_text.contains('>') {
        html_to_text(&source_text)
    } else {
        source_text
    };
    let lines = wrap_lines(&text, PDF_WRAP_CHARS);
    ensure!(!lines.is_empty(), "source document has no printable text");
    println!(
        "PDF export preview:\nSource: {}\nNew PDF: {}\nText lines: {}",
        source_path.display(),
        output_path.display(),
        lines.len()
    );
    require_apply(&format!(
        "Export PDF\nSource: {}\nNew PDF: {}\nText lines: {}",
        source_path.display(),
        output_path.display(),
        lines.len()
    ))?;
    let pdf = make_pdf(&lines);
    write_new(&output_path, &pdf)
}

fn checked_source(path: &Path) -> Result<std::path::PathBuf> {
    let source = path
        .canonicalize()
        .with_context(|| format!("open source document {}", path.display()))?;
    ensure!(source.is_file(), "source must be a regular file");
    let size = fs::metadata(&source)?.len();
    ensure!(
        size <= MAX_SOURCE_BYTES,
        "source document exceeds the {MAX_SOURCE_BYTES}-byte limit"
    );
    Ok(source)
}

fn checked_destination(destination: &Path, source: &Path) -> Result<std::path::PathBuf> {
    ensure!(
        !destination.exists(),
        "destination already exists and will not be overwritten: {}",
        destination.display()
    );
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .with_context(|| format!("open output folder for {}", destination.display()))?;
    ensure!(parent.is_dir(), "output parent must be a directory");
    let name = destination
        .file_name()
        .context("destination must include a file name")?;
    let output = parent.join(name);
    ensure!(
        output != source,
        "destination must not be the source document"
    );
    ensure!(
        output.extension().is_some(),
        "destination must have a file extension"
    );
    Ok(output)
}

fn require_apply(preview: &str) -> Result<()> {
    if let Some(approved) = crate::island::gui_confirm("Confirm document action", preview)? {
        ensure!(approved, "document operation cancelled");
        return Ok(());
    }

    print!("Type APPLY to create this document (anything else cancels): ");
    io::stdout().flush()?;
    let mut approval = String::new();
    io::stdin().read_line(&mut approval)?;
    if approval.trim() == "APPLY" {
        Ok(())
    } else {
        bail!("document operation cancelled; exact APPLY was not entered")
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("create new output {} without overwriting", path.display()))?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error).with_context(|| format!("write output {}", path.display()));
    }
    println!("Created: {} ({} bytes)", path.display(), bytes.len());
    Ok(())
}

fn html_to_text(html: &str) -> String {
    let mut plain = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag = String::new();
    let mut whitespace = false;
    for ch in html.chars() {
        if in_tag {
            if ch == '>' {
                let lower = tag.trim().to_ascii_lowercase();
                if lower.starts_with("/p")
                    || lower.starts_with("/h")
                    || lower.starts_with("/li")
                    || lower == "br/"
                    || lower == "br"
                {
                    append_newline(&mut plain);
                }
                in_tag = false;
                tag.clear();
            } else if tag.len() < 64 {
                tag.push(ch);
            }
            continue;
        }
        match ch {
            '<' => {
                in_tag = true;
                if !plain.is_empty() {
                    whitespace = true;
                }
            }
            '&' => {
                if whitespace && !plain.is_empty() && !plain.ends_with('\n') {
                    plain.push(' ');
                }
                whitespace = false;
                plain.push('&');
            }
            '\n' | '\r' | '\t' => whitespace = true,
            ch if ch.is_whitespace() => whitespace = true,
            ch => {
                if whitespace && !plain.is_empty() && !plain.ends_with('\n') {
                    plain.push(' ');
                }
                whitespace = false;
                plain.push(ch);
            }
        }
    }
    let plain = decode_entities(&plain);
    plain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn append_newline(text: &mut String) {
    while text.ends_with(' ') {
        text.pop();
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let mut entity = String::new();
        for next in chars.by_ref() {
            if next == ';' || entity.len() >= 12 {
                break;
            }
            entity.push(next);
        }
        let decoded = match entity.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            value if value.starts_with("#x") || value.starts_with("#X") => {
                u32::from_str_radix(&value[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            value if value.starts_with('#') => {
                value[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(decoded) = decoded {
            out.push(decoded);
        } else {
            out.push('&');
            out.push_str(&entity);
            if !entity.is_empty() {
                out.push(';');
            }
        }
    }
    out
}

fn wrap_lines(text: &str, width: usize) -> Vec<String> {
    let mut result = Vec::new();
    for source_line in text.lines() {
        let mut current = String::new();
        for word in source_line.split_whitespace() {
            if current.is_empty() {
                current.push_str(word);
            } else if current.chars().count() + 1 + word.chars().count() <= width {
                current.push(' ');
                current.push_str(word);
            } else {
                result.push(std::mem::take(&mut current));
                current.push_str(word);
            }
        }
        if !current.is_empty() {
            result.push(current);
        }
    }
    result
}

fn make_pdf(lines: &[String]) -> Vec<u8> {
    let page_lines = lines
        .chunks(PDF_LINES_PER_PAGE)
        .map(|chunk| chunk.to_vec())
        .collect::<Vec<_>>();
    let page_count = page_lines.len().max(1);
    let mut objects = vec![String::new(); 3 + page_count * 2];
    objects[0] = "<< /Type /Catalog /Pages 2 0 R >>".into();
    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", 4 + index * 2))
        .collect::<Vec<_>>()
        .join(" ");
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>");
    objects[2] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into();

    for (index, page) in page_lines.iter().enumerate() {
        let page_id = 4 + index * 2;
        let content_id = page_id + 1;
        objects[page_id - 1] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>"
        );
        let mut content = String::from("BT\n/F1 12 Tf\n50 790 Td\n");
        for (line_index, line) in page.iter().enumerate() {
            if line_index > 0 {
                content.push_str("0 -15 Td\n");
            }
            content.push('(');
            content.push_str(&pdf_literal(line));
            content.push_str(") Tj\n");
        }
        content.push_str("ET\n");
        objects[content_id - 1] = format!(
            "<< /Length {} >>\nstream\n{}endstream",
            content.as_bytes().len(),
            content
        );
    }

    let mut pdf = b"%PDF-1.4\n% DYNAMO-OS synthetic text export\n".to_vec();
    let mut offsets = vec![0usize];
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
    }
    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        )
        .as_bytes(),
    );
    pdf
}

fn pdf_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let ch = if ch.is_ascii_graphic() || ch == ' ' {
            ch
        } else {
            '?'
        };
        if matches!(ch, '(' | ')' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn clean(text: &str) -> String {
    text.chars()
        .take(500)
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}
