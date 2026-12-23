use vielpork::base::enums::DownloadResource;
use vielpork::base::structs::DownloadOptions;
use vielpork::downloader::Downloader;
use vielpork::error::Result;
use vielpork::reporters::boardcast_mpsc::ReporterBoardcastMpsc;
use vielpork::resolvers::url::UrlResolver;

#[tokio::main]
async fn main() -> Result<()> {
    let mut options = DownloadOptions::default()
        .with_save_path("fetch")
        .with_concurrency(2)
        .with_resume_download(true)
        .with_rate_limit(2 * 1024 * 1024)
        .with_per_connection_rate_limit(1024 * 1024)
        .with_retry_backoff(100, 5_000);
    // Files with a known size are split into 512 KiB Range chunks when the
    // server supports Range and no partial file exists yet.
    options.chunk_size = Some(512 * 1024);
    options
        .headers
        .push(("X-Example".to_string(), "vielpork".to_string()));

    let reporter = ReporterBoardcastMpsc::new(128);
    let downloader = Downloader::new(options, Box::new(UrlResolver::new()), Box::new(reporter))?;

    // Replace the placeholder with the URL you want to download.
    downloader
        .download_multi(vec![DownloadResource::Url(
            "https://example.com/".to_string(),
        )])
        .await
}
