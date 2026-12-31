//! Command-line dispatcher for local, mock-only web fixtures.
//!
//! These commands operate on local JSON fixtures. They do not open URLs,
//! contact a service, or submit forms.

use crate::tasks::web;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// Dispatch a mock-web command and its positional arguments.
///
/// Accepted forms:
/// - `search-catalog <fixture.json> <query>`
/// - `prepare-form <fixture.json> <json-object>`
/// - `inspect-download <fixture-file> <expected-name>`
/// - `export-prices <fixture.json> <output.csv>`
///
/// JSON arguments are passed as a single argv item. Callers can use `--` to
/// keep a query beginning with a dash from being interpreted by their shell.
pub(crate) fn run_web_command(args: &[String]) -> Result<()> {
    let Some(command) = args.first().map(String::as_str) else {
        print_usage();
        bail!("missing web command");
    };

    match command {
        "search-catalog" => {
            require_count(args, 3, "search-catalog <fixture.json> <query>")?;
            let found = web::search_local_catalog(&PathBuf::from(&args[1]), &args[2])?;
            println!("{}", serde_json::to_string_pretty(&found)?);
        }
        "prepare-form" => {
            require_count(args, 3, "prepare-form <fixture.json> <json-object>")?;
            let requested: Value =
                serde_json::from_str(&args[2]).context("parse form values as a JSON object")?;
            let requested: Map<String, Value> = requested
                .as_object()
                .cloned()
                .context("form values must be a JSON object")?;
            let prepared = web::prepare_local_form(&PathBuf::from(&args[1]), &requested)?;
            println!("Prepared values (not submitted):");
            println!("{}", serde_json::to_string_pretty(&prepared)?);
        }
        "inspect-download" => {
            require_count(args, 3, "inspect-download <fixture-file> <expected-name>")?;
            println!(
                "{}",
                web::describe_local_download(&PathBuf::from(&args[1]), &args[2])?
            );
        }
        "export-prices" => {
            require_count(args, 3, "export-prices <fixture.json> <output.csv>")?;
            web::collect_local_prices_csv(&PathBuf::from(&args[1]), &PathBuf::from(&args[2]))?;
        }
        _ => {
            print_usage();
            bail!("unknown web command {command:?}");
        }
    }
    Ok(())
}

fn require_count(args: &[String], expected: usize, syntax: &str) -> Result<()> {
    ensure!(
        args.len() == expected,
        "invalid arguments; expected `web {syntax}`"
    );
    Ok(())
}

fn print_usage() {
    eprintln!(
        "Usage: dynamo web <command>\n\
         Commands:\n\
           search-catalog <fixture.json> <query>\n\
           prepare-form <fixture.json> <json-object>\n\
           inspect-download <fixture-file> <expected-name>\n\
           export-prices <fixture.json> <output.csv>"
    );
}
