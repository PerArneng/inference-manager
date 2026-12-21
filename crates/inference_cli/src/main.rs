//! Thin binary composition root for `inference-manager`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use inference_core::{Engine, EngineEdges};
use inference_edges::{
    system_hostname, FsModelCatalog, FsStorageMonitor, HttpOpenAiChatClient, HttpPeerClient,
    OsProcessRunner, OsSystemMonitor, SystemClock, TcpPortProbe,
};
use inference_types::{
    normalize_peer_urls, DomainError, ManagerFileConfig, ModelEntry, Settings, SettingsError,
    ValidationReport, DEFAULT_NODE_NAME,
};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "inference-manager",
    version,
    about = "Discover, validate, start, stop, and monitor local AI inference engines"
)]
struct Cli {
    /// Path to optional manager YAML config file (overrides INFERENCE_MANAGER_CONFIG).
    #[arg(long, global = true)]
    config: Option<String>,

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

    /// Display name announced by this node (overrides INFERENCE_MANAGER_NAME).
    #[arg(long, global = true)]
    name: Option<String>,

    /// Node icon (`auto`, `apple`, `nvidia`, `amd`, `acer`, `intel`, `linux`, `server`).
    #[arg(long, global = true)]
    icon: Option<String>,

    /// Peer inference-manager base URL (repeatable; overrides INFERENCE_MANAGER_PEERS).
    #[arg(long = "peer", global = true)]
    peers: Vec<String>,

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
    /// Start the HTTP API, dark-mode Web UI, and Streamable HTTP MCP server.
    Serve,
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
    let env_lookup = |key: &str| std::env::var(key).ok();
    let file_cfg = load_manager_file_config(cli, &env_lookup)?;

    let name_explicit_in_file = file_cfg.as_ref().and_then(|f| f.name.as_ref()).is_some();
    let name_explicit_in_env = env_lookup("INFERENCE_MANAGER_NAME").is_some();
    let name_explicit_in_cli = cli.name.is_some();

    let mut settings = Settings::from_file_and_vars(file_cfg.as_ref(), env_lookup)?;

    if let Some(dir) = &cli.inference_dir {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            return Err(SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_DIR",
            }
            .into());
        }
        settings.inference_dir = trimmed.to_string();
    }
    if let Some(host) = &cli.host {
        let trimmed = host.trim();
        if trimmed.is_empty() {
            return Err(SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_HOST",
            }
            .into());
        }
        settings.host = trimmed.to_string();
    }
    if let Some(port) = cli.port {
        settings.port = port;
    }
    if let Some(timeout) = cli.stop_timeout_secs {
        settings.stop_timeout_secs = timeout;
    }
    if let Some(name) = &cli.name {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_NAME",
            }
            .into());
        }
        settings.node_name = trimmed.to_string();
    }
    if let Some(icon) = &cli.icon {
        let trimmed = icon.trim();
        if trimmed.is_empty() {
            return Err(SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_ICON",
            }
            .into());
        }
        settings.node_icon = trimmed.to_string();
    }
    if !cli.peers.is_empty() {
        settings.peers = normalize_peer_urls(cli.peers.iter().cloned());
    }

    if !name_explicit_in_file
        && !name_explicit_in_env
        && !name_explicit_in_cli
        && settings.node_name == DEFAULT_NODE_NAME
    {
        if let Some(hostname) = system_hostname() {
            settings.node_name = hostname;
        }
    }

    Ok(settings)
}

#[allow(clippy::disallowed_methods)]
fn load_manager_file_config(
    cli: &Cli,
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Result<Option<ManagerFileConfig>, DomainError> {
    if let Some(explicit) = cli
        .config
        .clone()
        .or_else(|| env_lookup("INFERENCE_MANAGER_CONFIG"))
    {
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return Err(SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_CONFIG",
            }
            .into());
        }
        let path = PathBuf::from(trimmed);
        return read_manager_config(&path).map(Some);
    }

    let base_settings = Settings::from_vars(env_lookup)?;
    let candidate_dir = cli
        .inference_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&base_settings.inference_dir);
    let default_path = Path::new(candidate_dir).join("manager.yaml");
    if default_path.is_file() {
        info!(path = %default_path.display(), "loading manager configuration");
        return read_manager_config(&default_path).map(Some);
    }

    Ok(None)
}

#[allow(clippy::disallowed_methods)]
fn read_manager_config(path: &Path) -> Result<ManagerFileConfig, DomainError> {
    let raw = fs::read_to_string(path).map_err(|err| SettingsError::InvalidConfigFile {
        message: format!("failed to read `{}`: {err}", path.display()),
    })?;
    ManagerFileConfig::parse_yaml(&raw).map_err(DomainError::from)
}

fn build_engine(settings: &Settings) -> Arc<Engine> {
    let clock = Arc::new(SystemClock::new());
    let catalog = Arc::new(FsModelCatalog::new(&settings.inference_dir));
    let process_runner = Arc::new(OsProcessRunner::new(Duration::from_secs(
        settings.stop_timeout_secs,
    )));
    let system_monitor = Arc::new(OsSystemMonitor::new());
    let storage_monitor = Arc::new(FsStorageMonitor::new(&settings.inference_dir));
    let peer_client = Arc::new(HttpPeerClient::new());
    let port_probe = Arc::new(TcpPortProbe::new());
    let chat_client = Arc::new(HttpOpenAiChatClient::new());

    Arc::new(Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner,
        system_monitor,
        storage_monitor,
        peer_client,
        port_probe,
        chat_client,
        node_name: settings.node_name.clone(),
        node_icon: settings.node_icon.clone(),
        peers: settings.peers.clone(),
    }))
}

fn run_command(
    cli: &Cli,
    settings: &Settings,
    engine: &Arc<Engine>,
) -> Result<ExitCode, DomainError> {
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
        Command::Serve => run_serve(settings, Arc::clone(engine)),
    }
}

fn run_serve(settings: &Settings, engine: Arc<Engine>) -> Result<ExitCode, DomainError> {
    info!(
        host = %settings.host,
        port = settings.port,
        inference_dir = %settings.inference_dir,
        node_name = %settings.node_name,
        node_icon = %settings.node_icon,
        peers = settings.peers.len(),
        "starting inference-manager HTTP server"
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| {
            DomainError::Process(format!("failed to initialize async runtime: {err}"))
        })?;

    let serve_result = runtime.block_on(inference_web::serve(
        Arc::clone(&engine),
        &settings.host,
        settings.port,
        shutdown_signal(),
    ));

    info!("shutting down managed inference processes");
    if let Err(err) = engine.shutdown() {
        error!(error = %err, "error stopping managed inference processes during shutdown");
    }

    match serve_result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(err) => {
            print_error(&format!("server error: {err}"));
            Ok(ExitCode::FAILURE)
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            warn!(error = %err, "failed to install Ctrl+C signal handler");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                warn!(error = %err, "failed to install SIGTERM signal handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {
            info!("received Ctrl+C, initiating graceful shutdown");
        }
        () = terminate => {
            info!("received SIGTERM, initiating graceful shutdown");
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
        let size = format_bytes(entry.size_bytes);
        match &entry.config {
            Some(config) => {
                print_line(&format!(
                    "{}\t{:?}\tport={}\tapi={}\tctx={}\tparallel={}\tsize={}\tname={}",
                    entry.id,
                    entry.status,
                    config.port,
                    config.api_type,
                    config.context_length,
                    config.max_concurrent_requests,
                    size,
                    config.name
                ));
            }
            None => {
                print_line(&format!(
                    "{}\t{:?}\tsize={}\tissues={}",
                    entry.id,
                    entry.status,
                    size,
                    entry.issues.len()
                ));
            }
        }
    }
    Ok(())
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit_idx = 0usize;
    while value >= 1024.0 && unit_idx < UNITS.len() - 1 {
        value /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 || value >= 100.0 {
        format!("{value:.0}{}", UNITS[unit_idx])
    } else {
        format!("{value:.1}{}", UNITS[unit_idx])
    }
}

#[allow(clippy::print_stdout)]
fn print_line(line: &str) {
    println!("{line}");
}

#[allow(clippy::print_stderr)]
fn print_error(line: &str) {
    eprintln!("{line}");
}
