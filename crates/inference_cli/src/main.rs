//! Thin binary composition root for `inference-manager`.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use inference_core::{Engine, EngineEdges, SystemMonitor};
use inference_edges::{FsModelCatalog, OsProcessRunner, SystemClock};
use inference_types::{
    DomainError, MemoryInfo, ModelEntry, Settings, SystemTelemetry, ValidationReport,
};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "inference-manager",
    version,
    about = "Discover, validate, start, stop, and monitor local AI inference engines"
)]
struct Cli {
    /// Directory containing `<model>/inference.yaml` subdirectories.
    #[arg(long, global = true)]
    inference_dir: Option<String>,

    /// Bind host for the HTTP server (overrides INFERENCE_MANAGER_HOST).
    #[arg(long, global = true)]
    host: Option<String>,

    /// Bind port for the HTTP server (overrides INFERENCE_MANAGER_PORT).
    #[arg(long, global = true, value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,

    /// Grace timeout in seconds before escalating SIGTERM to SIGKILL.
    #[arg(long, global = true, value_parser = clap::value_parser!(u64).range(1..))]
    stop_timeout_secs: Option<u64>,

    /// Output machine-readable JSON where supported.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate all discovered `<subdir>/inference.yaml` files against the schema.
    Validate,
    /// List all discovered inference models and their validation status.
    List,
    /// Start the HTTP API, Web UI, and MCP server (wired in spec #4).
    Serve,
}

/// Temporary stub `SystemMonitor` used until spec #3 provides `OsSystemMonitor`.
struct NoopSystemMonitor;

impl SystemMonitor for NoopSystemMonitor {
    fn snapshot(&self, now_unix_secs: u64) -> Result<SystemTelemetry, DomainError> {
        Ok(SystemTelemetry {
            collected_at_unix_secs: now_unix_secs,
            gpus: Vec::new(),
            memory: MemoryInfo::default(),
        })
    }
}

fn main() -> ExitCode {
    init_tracing();

    let cli = Cli::parse();
    let settings = match load_settings(&cli) {
        Ok(settings) => settings,
        Err(err) => {
            print_error(&format!("configuration error: {err}"));
            return ExitCode::FAILURE;
        }
    };

    let engine = build_engine(&settings);

    match run_command(&cli, &settings, &engine) {
        Ok(code) => code,
        Err(err) => {
            print_error(&format!("error: {err}"));
            ExitCode::FAILURE
        }
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[allow(clippy::disallowed_methods)]
fn load_settings(cli: &Cli) -> Result<Settings, DomainError> {
    let mut settings = Settings::from_vars(|key| std::env::var(key).ok())?;
    if let Some(dir) = &cli.inference_dir {
        settings.inference_dir = dir.clone();
    }
    if let Some(host) = &cli.host {
        settings.host = host.clone();
    }
    if let Some(port) = cli.port {
        settings.port = port;
    }
    if let Some(timeout) = cli.stop_timeout_secs {
        settings.stop_timeout_secs = timeout;
    }
    Ok(settings)
}

fn build_engine(settings: &Settings) -> Engine {
    let clock = Arc::new(SystemClock::new());
    let catalog = Arc::new(FsModelCatalog::new(&settings.inference_dir));
    let process_runner = Arc::new(OsProcessRunner::new(Duration::from_secs(
        settings.stop_timeout_secs,
    )));
    let system_monitor = Arc::new(NoopSystemMonitor);

    Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner,
        system_monitor,
    })
}

fn run_command(cli: &Cli, settings: &Settings, engine: &Engine) -> Result<ExitCode, DomainError> {
    match cli.command {
        Command::Validate => {
            let report = engine.validate_all()?;
            print_validation_report(&report, cli.json)?;
            if report.is_all_valid() {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::FAILURE)
            }
        }
        Command::List => {
            let models = engine.list_models()?;
            print_model_list(&models, cli.json)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Serve => {
            info!(
                host = %settings.host,
                port = settings.port,
                inference_dir = %settings.inference_dir,
                "serve command invoked (HTTP/Web/MCP server wired in spec #4)"
            );
            print_line(&format!(
                "inference-manager serve is not yet wired (coming in spec #4); bind={}:{}, inference_dir={}",
                settings.host, settings.port, settings.inference_dir
            ));
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn print_validation_report(report: &ValidationReport, json: bool) -> Result<(), DomainError> {
    if json {
        let rendered = serde_json::to_string_pretty(report)
            .map_err(|err| DomainError::Validation(format!("failed to serialize report: {err}")))?;
        print_line(&rendered);
        return Ok(());
    }

    print_line(&format!(
        "Validated {} model(s): {} valid, {} invalid",
        report.total, report.valid, report.invalid
    ));
    for entry in &report.entries {
        if entry.valid {
            print_line(&format!("  [OK]      {} ({})", entry.id, entry.config_path));
        } else {
            print_line(&format!("  [INVALID] {} ({})", entry.id, entry.config_path));
            for issue in &entry.issues {
                print_line(&format!("            - {}: {}", issue.path, issue.message));
            }
        }
    }
    Ok(())
}

fn print_model_list(models: &[ModelEntry], json: bool) -> Result<(), DomainError> {
    if json {
        let rendered = serde_json::to_string_pretty(models)
            .map_err(|err| DomainError::Catalog(format!("failed to serialize models: {err}")))?;
        print_line(&rendered);
        return Ok(());
    }

    if models.is_empty() {
        print_line("No inference models discovered.");
        return Ok(());
    }

    for entry in models {
        match &entry.config {
            Some(config) => {
                print_line(&format!(
                    "{}\t{:?}\tport={}\tapi={}\tname={}",
                    entry.id, entry.status, config.port, config.api_type, config.name
                ));
            }
            None => {
                print_line(&format!(
                    "{}\t{:?}\tissues={}",
                    entry.id,
                    entry.status,
                    entry.issues.len()
                ));
            }
        }
    }
    Ok(())
}

#[allow(clippy::print_stdout)]
fn print_line(line: &str) {
    println!("{line}");
}

#[allow(clippy::print_stderr)]
fn print_error(line: &str) {
    eprintln!("{line}");
}
