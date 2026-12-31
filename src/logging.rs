use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use std::{env, path::PathBuf, time::Instant};

fn database() -> Result<Connection> {
    let path = env::var_os("DYNAMO_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dynamo.sqlite3"));
    let db =
        Connection::open(&path).with_context(|| format!("open log database {}", path.display()))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS steps (
           id INTEGER PRIMARY KEY,
           started_at TEXT NOT NULL,
           operation TEXT NOT NULL,
           duration_ms INTEGER NOT NULL,
           status TEXT NOT NULL,
           detail TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS model_usage (
           id INTEGER PRIMARY KEY,
           started_at TEXT NOT NULL,
           operation TEXT NOT NULL,
           model TEXT NOT NULL,
           input_tokens INTEGER,
           output_tokens INTEGER,
           estimated_cost_usd REAL
         );",
    )?;
    Ok(db)
}

pub(crate) fn record_model_usage(
    operation: &str,
    model: &str,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
) -> Result<()> {
    let input_rate = match model {
        "gemini-3.5-flash-lite" => Some(0.30),
        "gemini-helium" => Some(1.50),
        "gpt-5.4-mini" => Some(1.50),
        "claude-sonnet-5-6" => Some(2.00),
        _ => None,
    };
    let output_rate = match model {
        "gemini-3.5-flash-lite" => Some(2.50),
        "gemini-helium" => Some(7.50),
        "gpt-5.4-mini" => Some(9.00),
        "claude-sonnet-5-6" => Some(10.00),
        _ => None,
    };
    let estimated_cost = match (input_rate, output_rate, input_tokens, output_tokens) {
        (Some(input_rate), Some(output_rate), Some(input), Some(output)) => {
            Some((input as f64 * input_rate + output as f64 * output_rate) / 1_000_000.0)
        }
        _ => None,
    };
    let db = database()?;
    db.execute(
        "INSERT INTO model_usage(started_at, operation, model, input_tokens, output_tokens, estimated_cost_usd) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            chrono::Utc::now().to_rfc3339(),
            operation,
            model,
            input_tokens.map(|value| value as i64),
            output_tokens.map(|value| value as i64),
            estimated_cost
        ],
    )?;
    Ok(())
}

pub(crate) fn show_location() -> Result<()> {
    let path = env::var("DYNAMO_DB").unwrap_or_else(|_| "dynamo.sqlite3".into());
    println!("log database: {path}");
    let _ = database()?;
    Ok(())
}

pub(crate) fn record(operation: &str, started: Instant, status: &str, detail: &str) -> Result<()> {
    let db = database()?;
    db.execute(
        "INSERT INTO steps(started_at, operation, duration_ms, status, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![chrono::Utc::now().to_rfc3339(), operation, started.elapsed().as_millis() as i64, status, detail],
    )?;
    Ok(())
}
