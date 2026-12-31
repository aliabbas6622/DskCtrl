mod files;
mod office;
mod powershell;
pub(crate) mod web;

pub(crate) use files::FileTask;
pub(crate) use files::run as run_file_task;
pub(crate) use office::{
    OfficeSpreadsheetTask, edit_first_heading, export_text_pdf, run_office_spreadsheet_task,
};
pub(crate) use powershell::{PowerShellTask, run as run_powershell_task};
