use crate::config::load_provider_settings;
use anyhow::Result;

/// Show configured API model and local CLI presence without probing credentials.
pub(crate) fn show_status() -> Result<()> {
    println!("Provider status");
    match load_provider_settings() {
        Ok(settings) => println!(
            "API task provider: {} ({})",
            settings.kind.label(),
            settings.model
        ),
        Err(error) => println!("API task provider is not configured: {error}"),
    }

    println!("\nLocal CLI providers (text replies via ask):");
    for status in crate::providers::discover_cli_providers() {
        let location = status
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "not found on PATH".to_owned());
        let integration = if status.ready_for_dynamo {
            "ready"
        } else {
            "not connected to the DYNAMO task loop"
        };
        println!(
            "- {} [{}] {} — {} — {} ({})",
            status.label, status.id, status.executable, status.protocol, location, integration
        );
    }
    Ok(())
}
