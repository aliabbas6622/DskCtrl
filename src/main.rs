mod agent;
mod app;
mod browser;
mod budget;
mod config;
mod gemini;
mod island;
mod logging;
mod platform;
mod providers;
mod search;
mod speech;
mod tasks;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    app::run().await
}
