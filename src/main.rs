use clap::{Parser, Subcommand};
use std::path::PathBuf;
use vielpork::{
    base::enums::DownloadResource,
    base::structs::DownloadOptions,
    config::{Config, ConfigManager},
    downloader::Downloader,
    reporters::boardcast_mpsc::ReporterBoardcastMpsc,
    resolvers::url::UrlResolver,
};

#[derive(Debug, Clone)]
struct DownloadInput {
    url: String,
    save_dir: Option<PathBuf>,
    concurrency: Option<u32>,
    timeout: Option<u64>,
    verbose: bool,
    user_agent: Option<String>,
    retries: Option<u32>,
    resume: bool,
    no_range: bool,
    chunk_size: Option<u64>,
    rate_limit: Option<u64>,
    per_connection_rate_limit: Option<u64>,
    retry_base_delay_ms: Option<u64>,
    retry_max_delay_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct DownloadConfig {
    url: String,
    save_dir: PathBuf,
    concurrency: u32,
    timeout: u64,
    verbose: bool,
    user_agent: Option<String>,
    retries: u32,
    resume: bool,
    enable_range: bool,
    chunk_size: Option<u64>,
    rate_limit: Option<u64>,
    per_connection_rate_limit: Option<u64>,
    retry_base_delay_ms: Option<u64>,
    retry_max_delay_ms: Option<u64>,
}

#[derive(Parser, Debug)]
#[command(
    name = "vielpork-cli",
    version = "0.1.3",
    author = "Hako Chest <zoneherobrine@gmail.com>",
    about = "A concurrent HTTP file downloader",
    long_about = "vielpork is a concurrent HTTP file downloader with extensible reporting and resolution strategies."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// URL to download (shorthand for download command)
    #[arg(value_name = "URL", global = true)]
    url: Option<String>,

    /// Directory to save the file
    #[arg(
        short,
        long,
        value_name = "PATH",
        help = "Directory to save the downloaded file",
        global = true
    )]
    save_dir: Option<PathBuf>,

    /// Number of concurrent connections
    #[arg(
        short,
        long,
        value_name = "NUM",
        help = "Number of concurrent connections for downloads",
        global = true
    )]
    concurrency: Option<u32>,

    /// Request timeout in seconds
    #[arg(
        short,
        long,
        value_name = "SECONDS",
        help = "Request timeout in seconds",
        global = true
    )]
    timeout: Option<u64>,

    /// Enable verbose output
    #[arg(short, long, help = "Enable verbose output", global = true)]
    verbose: bool,

    /// Custom User-Agent
    #[arg(
        short,
        long,
        value_name = "USER_AGENT",
        help = "Custom User-Agent header for requests",
        global = true
    )]
    user_agent: Option<String>,

    /// Max retries for failed downloads
    #[arg(
        short,
        long,
        value_name = "NUM",
        help = "Maximum number of retries for failed downloads",
        global = true
    )]
    retries: Option<u32>,

    /// Resume a partial file using Range requests
    #[arg(
        long,
        help = "Resume a partial file using Range requests (requires server Range support)",
        global = true
    )]
    resume: bool,

    /// Disable all Range requests
    #[arg(
        long,
        help = "Disable Range requests (also disables resume and chunked downloads)",
        global = true
    )]
    no_range: bool,

    /// Chunk size for parallel Range downloads
    #[arg(
        long,
        value_name = "BYTES",
        help = "Range chunk size in bytes for parallel downloads (0 = automatic)",
        global = true
    )]
    chunk_size: Option<u64>,

    /// Global byte-per-second rate limit
    #[arg(
        long,
        value_name = "BYTES_PER_SEC",
        help = "Global byte-per-second rate limit (0 = unlimited)",
        global = true
    )]
    rate_limit: Option<u64>,

    /// Per-connection byte-per-second rate limit
    #[arg(
        long,
        value_name = "BYTES_PER_SEC",
        help = "Per-connection byte-per-second rate limit (0 = unlimited)",
        global = true
    )]
    per_connection_rate_limit: Option<u64>,

    /// Base delay for exponential retry backoff
    #[arg(
        long,
        value_name = "MS",
        help = "Base delay in milliseconds for exponential retry backoff",
        global = true
    )]
    retry_base_delay_ms: Option<u64>,

    /// Maximum delay for exponential retry backoff
    #[arg(
        long,
        value_name = "MS",
        help = "Maximum delay in milliseconds for exponential retry backoff",
        global = true
    )]
    retry_max_delay_ms: Option<u64>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Download a file from a URL
    Download {
        /// URL to download
        #[arg(value_name = "URL", required = true)]
        url: String,

        /// Directory to save the file
        #[arg(
            short,
            long,
            value_name = "PATH",
            help = "Directory to save the downloaded file"
        )]
        save_dir: Option<PathBuf>,

        /// Number of concurrent connections
        #[arg(
            short,
            long,
            value_name = "NUM",
            help = "Number of concurrent connections for downloads"
        )]
        concurrency: Option<u32>,

        /// Request timeout in seconds
        #[arg(
            short,
            long,
            value_name = "SECONDS",
            help = "Request timeout in seconds"
        )]
        timeout: Option<u64>,

        /// Enable verbose output
        #[arg(short, long, help = "Enable verbose output")]
        verbose: bool,

        /// Custom User-Agent
        #[arg(
            short,
            long,
            value_name = "USER_AGENT",
            help = "Custom User-Agent header for requests"
        )]
        user_agent: Option<String>,

        /// Max retries for failed downloads
        #[arg(
            short,
            long,
            value_name = "NUM",
            help = "Maximum number of retries for failed downloads"
        )]
        retries: Option<u32>,

        /// Resume a partial file using Range requests
        #[arg(
            long,
            help = "Resume a partial file using Range requests (requires server Range support)"
        )]
        resume: bool,

        /// Disable all Range requests
        #[arg(
            long,
            help = "Disable Range requests (also disables resume and chunked downloads)"
        )]
        no_range: bool,

        /// Chunk size for parallel Range downloads
        #[arg(
            long,
            value_name = "BYTES",
            help = "Range chunk size in bytes for parallel downloads (0 = automatic)"
        )]
        chunk_size: Option<u64>,

        /// Global byte-per-second rate limit
        #[arg(
            long,
            value_name = "BYTES_PER_SEC",
            help = "Global byte-per-second rate limit (0 = unlimited)"
        )]
        rate_limit: Option<u64>,

        /// Per-connection byte-per-second rate limit
        #[arg(
            long,
            value_name = "BYTES_PER_SEC",
            help = "Per-connection byte-per-second rate limit (0 = unlimited)"
        )]
        per_connection_rate_limit: Option<u64>,

        /// Base delay for exponential retry backoff
        #[arg(
            long,
            value_name = "MS",
            help = "Base delay in milliseconds for exponential retry backoff"
        )]
        retry_base_delay_ms: Option<u64>,

        /// Maximum delay for exponential retry backoff
        #[arg(
            long,
            value_name = "MS",
            help = "Maximum delay in milliseconds for exponential retry backoff"
        )]
        retry_max_delay_ms: Option<u64>,
    },

    /// Manage configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand, Debug)]
enum ConfigAction {
    /// Show current configuration
    Show,

    /// Get a configuration value
    Get {
        /// Configuration key
        #[arg(value_name = "KEY")]
        key: String,
    },

    /// Set a configuration value
    Set {
        /// Configuration key
        #[arg(value_name = "KEY")]
        key: String,

        /// Configuration value
        #[arg(value_name = "VALUE")]
        value: String,
    },

    /// Reset to default configuration
    Reset,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Config { action }) => {
            handle_config(action)?;
            Ok(())
        }
        Some(Commands::Download {
            url,
            save_dir,
            concurrency,
            timeout,
            verbose,
            user_agent,
            retries,
            resume,
            no_range,
            chunk_size,
            rate_limit,
            per_connection_rate_limit,
            retry_base_delay_ms,
            retry_max_delay_ms,
        }) => {
            let config = merge_download_args(DownloadInput {
                url,
                save_dir,
                concurrency,
                timeout,
                verbose,
                user_agent,
                retries,
                resume,
                no_range,
                chunk_size,
                rate_limit,
                per_connection_rate_limit,
                retry_base_delay_ms,
                retry_max_delay_ms,
            })?;
            perform_download(config).await
        }
        None => {
            // If no subcommand and URL is provided, treat it as a download
            if let Some(url) = cli.url {
                let config = merge_download_args(DownloadInput {
                    url,
                    save_dir: cli.save_dir,
                    concurrency: cli.concurrency,
                    timeout: cli.timeout,
                    verbose: cli.verbose,
                    user_agent: cli.user_agent,
                    retries: cli.retries,
                    resume: cli.resume,
                    no_range: cli.no_range,
                    chunk_size: cli.chunk_size,
                    rate_limit: cli.rate_limit,
                    per_connection_rate_limit: cli.per_connection_rate_limit,
                    retry_base_delay_ms: cli.retry_base_delay_ms,
                    retry_max_delay_ms: cli.retry_max_delay_ms,
                })?;
                perform_download(config).await
            } else {
                // No command and no URL - show brief help
                eprintln!("Usage: vielpork-cli <URL> [OPTIONS]");
                eprintln!("       vielpork-cli <COMMAND> [OPTIONS]");
                eprintln!("\nRun 'vielpork-cli --help' for more information");
                Ok(())
            }
        }
    }
}

fn handle_config(action: ConfigAction) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        ConfigAction::Show => {
            let config = ConfigManager::load()?;
            ConfigManager::display(&config);
        }
        ConfigAction::Get { key } => {
            let config = ConfigManager::load()?;
            match ConfigManager::get(&config, &key) {
                Some(value) => println!("{}: {}", key, value),
                None => return Err(format!("Unknown config key: {key}").into()),
            }
        }
        ConfigAction::Set { key, value } => {
            let mut config = ConfigManager::load()?;
            ConfigManager::set(&mut config, &key, &value)?;
            ConfigManager::save(&config)?;
            println!("✅ Config updated: {} = {}", key, value);
        }
        ConfigAction::Reset => {
            let default_config = Config::default();
            ConfigManager::save(&default_config)?;
            println!("✅ Configuration reset to defaults");
            ConfigManager::display(&default_config);
        }
    }
    Ok(())
}

/// Normalize URL by adding https:// prefix if protocol is missing
fn normalize_url(url: &str) -> String {
    let url = url.trim();

    // Leave any explicit scheme alone; only add the default for bare hosts.
    if url.contains("://") {
        url.to_string()
    } else {
        // Add https:// prefix for protocol-less URLs
        format!("https://{}", url)
    }
}

fn merge_download_args(input: DownloadInput) -> Result<DownloadConfig, Box<dyn std::error::Error>> {
    let config = ConfigManager::load()?;
    if input.no_range && input.resume {
        return Err("--resume cannot be combined with --no-range"
            .to_string()
            .into());
    }

    // Normalize URL - add https:// if protocol is missing
    let normalized_url = normalize_url(&input.url);

    let save_dir = input
        .save_dir
        .unwrap_or_else(|| PathBuf::from(&config.download_dir));
    let concurrency = input.concurrency.unwrap_or(config.concurrency);
    let timeout = input.timeout.unwrap_or(config.timeout);
    let retries = input.retries.unwrap_or(config.max_retries);
    let user_agent = input.user_agent.or(config.user_agent);

    if concurrency == 0 {
        return Err("concurrency must be at least 1".to_string().into());
    }
    if timeout == 0 {
        return Err("timeout must be at least 1 second".to_string().into());
    }

    Ok(DownloadConfig {
        url: normalized_url,
        save_dir,
        concurrency,
        timeout,
        verbose: input.verbose,
        user_agent,
        retries,
        resume: input.resume,
        enable_range: !input.no_range,
        chunk_size: input.chunk_size,
        rate_limit: input.rate_limit,
        per_connection_rate_limit: input.per_connection_rate_limit,
        retry_base_delay_ms: input.retry_base_delay_ms,
        retry_max_delay_ms: input.retry_max_delay_ms,
    })
}

async fn perform_download(config: DownloadConfig) -> Result<(), Box<dyn std::error::Error>> {
    let DownloadConfig {
        url,
        save_dir,
        concurrency,
        timeout,
        verbose,
        user_agent,
        retries,
        resume,
        enable_range,
        chunk_size,
        rate_limit,
        per_connection_rate_limit,
        retry_base_delay_ms,
        retry_max_delay_ms,
    } = config;
    if verbose {
        println!("🚀 Starting vielpork downloader");
        println!("📥 URL: {}", url);
        println!("📁 Save directory: {}", save_dir.display());
        println!("🔄 Concurrency: {}", concurrency);
        println!("⏱️  Timeout: {}s", timeout);
        println!(
            "↪️  Resume: {}",
            if resume { "enabled" } else { "disabled" }
        );
        println!(
            "📏 Range: {}",
            if enable_range { "enabled" } else { "disabled" }
        );
        if let Some(size) = chunk_size {
            println!("🧩 Chunk size: {} bytes", size);
        }
        if let Some(limit) = rate_limit {
            println!("🐢 Rate limit: {} bytes/s", limit);
        }
        if let Some(limit) = per_connection_rate_limit {
            println!("🐢 Per-connection rate limit: {} bytes/s", limit);
        }
        println!();
    }

    // Create save directory if it doesn't exist
    tokio::fs::create_dir_all(&save_dir).await?;

    // Configure download options
    let mut options = DownloadOptions {
        save_path: save_dir.to_string_lossy().to_string(),
        concurrency,
        timeout,
        max_retries: retries,
        user_agent,
        resume_download: resume,
        enable_range,
        chunk_size,
        rate_limit,
        per_connection_rate_limit,
        ..Default::default()
    };
    if let Some(base_ms) = retry_base_delay_ms {
        options.retry_base_delay_ms = base_ms;
    }
    if let Some(max_ms) = retry_max_delay_ms {
        options.retry_max_delay_ms = max_ms;
    }

    // Initialize resolver and reporter
    let resolver = Box::new(UrlResolver::new());
    let reporter = Box::new(ReporterBoardcastMpsc::new(128));

    // Create downloader
    let downloader = Downloader::new(options, resolver, reporter.clone())?;

    if verbose {
        println!("✨ Downloader initialized");
    }

    // Create a channel for the monitor task to signal completion
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    // Create a broadcast channel to signal monitor task to stop waiting
    let (stop_tx, mut stop_rx) = tokio::sync::broadcast::channel::<()>(1);

    // Set up progress monitoring in a separate task
    let reporter_clone = reporter.clone();
    let _monitor_handle = tokio::spawn(async move {
        let mut rx = reporter_clone.subscribe_mpsc();
        let mut download_started = false;
        let mut finished_count = 0;
        let mut last_event_time = std::time::Instant::now();
        let expected_count = 1; // We're downloading 1 URL

        // Timeout for no events: 30 seconds without any event = failure
        // This allows arbitrarily long downloads as long as there are periodic updates
        let event_idle_timeout = tokio::time::Duration::from_secs(30);

        loop {
            // Calculate time remaining since last event
            let elapsed_since_last_event = last_event_time.elapsed();
            let timeout_duration = if elapsed_since_last_event >= event_idle_timeout {
                // Already exceeded idle timeout - fail immediately
                tokio::time::Duration::from_secs(0)
            } else {
                // Wait for remaining time
                event_idle_timeout - elapsed_since_last_event
            };

            tokio::select! {
                // Monitor for progress events
                result = tokio::time::timeout(timeout_duration, rx.recv()) => {
                    match result {
                        Ok(Some(event)) => {
                            last_event_time = std::time::Instant::now(); // Reset idle timer on any event
                            match event {
                                vielpork::base::enums::ProgressEvent::Start { task_id, total } => {
                                    download_started = true;
                                    println!(
                                        "\n📦 Task {}: Starting download ({} bytes)",
                                        task_id,
                                        format_bytes(total)
                                    );
                                }
                                vielpork::base::enums::ProgressEvent::Update { task_id, progress } => {
                                    let downloaded = format_bytes(progress.bytes_downloaded);
                                    let total = format_bytes(progress.total_bytes);
                                    let rate = format_bytes(progress.rate as u64);

                                    print!(
                                        "\r📥 Task {}: {} / {} ({:.1}%) - {}/s",
                                        task_id,
                                        downloaded,
                                        total,
                                        progress.progress_percentage,
                                        rate
                                    );
                                    let _ = std::io::Write::flush(&mut std::io::stdout());
                                }
                                vielpork::base::enums::ProgressEvent::Finish { task_id, finish } => {
                                    println!(); // New line after progress
                                    finished_count += 1;
                                    match finish {
                                        vielpork::base::enums::DownloadResult::Success {
                                            path,
                                            size,
                                            duration,
                                        } => {
                                            println!(
                                                "✅ Task {}: Completed! Saved to: {}",
                                                task_id,
                                                path.display()
                                            );
                                            println!(
                                                "   Size: {}, Time: {:.2}s",
                                                format_bytes(size),
                                                duration.as_secs_f64()
                                            );
                                        }
                                        vielpork::base::enums::DownloadResult::Failed {
                                            error,
                                            retryable,
                                        } => {
                                            println!("❌ Task {}: Failed! Error: {}{}", task_id, error, if
                                                retryable
                                            {
                                                " (retryable)"
                                            } else {
                                                ""
                                            });
                                        }
                                        vielpork::base::enums::DownloadResult::Canceled => {
                                            println!("⏹️  Task {}: Canceled", task_id);
                                        }
                                    }
                                    // Exit after all tasks are finished and signal completion
                                    if finished_count >= expected_count {
                                        let _ = tx.send(()); // Signal main task that download is complete
                                        break;
                                    }
                                }
                                vielpork::base::enums::ProgressEvent::OperationResult {
                                    operation,
                                    task_id,
                                    code,
                                    message,
                                } => {
                                    if code == 0 {
                                        println!("\nℹ️  Task {}: {} - {}", task_id, operation, message);
                                    } else {
                                        println!(
                                            "\n⚠️  Task {}: {} - {} (code: {})",
                                            task_id,
                                            operation,
                                            message,
                                            code
                                        );
                                    }
                                    if !download_started && code != 0 {
                                        let _ = tx.send(()); // Signal error completion
                                        break;
                                    }
                                }
                            }
                        }
                        Ok(None) => {
                            // Channel closed (no more events will be sent)
                            let _ = tx.send(());
                            break;
                        }
                        Err(_) => {
                            // Timeout occurred - no events received within idle timeout
                            // This indicates the download is stuck/stalled
                            let _ = tx.send(());
                            break;
                        }
                    }
                }
                // Stop signal from main task - exit monitoring
                _ = stop_rx.recv() => {
                    break;
                }
            }
        }
    });

    // Perform download with timeout to prevent hanging
    let download_result = tokio::time::timeout(
        tokio::time::Duration::from_secs(timeout),
        downloader.download_multi(vec![DownloadResource::Url(url.clone())]),
    )
    .await;

    let result: Result<(), Box<dyn std::error::Error>> = match download_result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => {
            if verbose {
                eprintln!("\n❌ Download error: {}", e);
            }
            Err(e.into())
        }
        Err(_) => {
            let _ = stop_tx.send(());
            if verbose {
                eprintln!("\n⏱️  Download timeout after {} seconds", timeout);
            }
            Err(format!("download timed out after {timeout} seconds").into())
        }
    };

    // Wait for the monitor task to finish and report completion
    // Give extra time for monitor to process remaining events
    let _ = tokio::time::timeout(tokio::time::Duration::from_secs(5), rx).await;

    if verbose {
        println!("✨ Download operation completed");
    }

    result
}

/// Format bytes to human readable string
fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;

    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }

    if unit_idx == 0 {
        format!("{} {}", size as u64, UNITS[unit_idx])
    } else {
        format!("{:.2} {}", size, UNITS[unit_idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_url_with_https() {
        let url = "https://example.com";
        assert_eq!(normalize_url(url), "https://example.com");
    }

    #[test]
    fn test_normalize_url_with_http() {
        let url = "http://example.com";
        assert_eq!(normalize_url(url), "http://example.com");
    }

    #[test]
    fn test_normalize_url_with_ftp() {
        let url = "ftp://example.com";
        assert_eq!(normalize_url(url), "ftp://example.com");
    }

    #[test]
    fn test_normalize_url_without_protocol() {
        let url = "example.com";
        assert_eq!(normalize_url(url), "https://example.com");
    }

    #[test]
    fn test_normalize_url_without_protocol_www() {
        let url = "www.example.com";
        assert_eq!(normalize_url(url), "https://www.example.com");
    }

    #[test]
    fn test_normalize_url_with_whitespace() {
        let url = "  example.com  ";
        assert_eq!(normalize_url(url), "https://example.com");
    }

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.00 MB");
    }
}
