//! Small, local spreadsheet helpers built around UTF-8 CSV files.

mod documents;
mod spreadsheet;

pub(crate) use documents::{edit_first_heading, export_text_pdf};
pub(crate) use spreadsheet::{OfficeSpreadsheetTask, run as run_office_spreadsheet_task};
