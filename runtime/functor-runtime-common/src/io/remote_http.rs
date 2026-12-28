//! Downloads remote (URL) assets over HTTP(S), for the desktop and Quest
//! shells. TLS is rustls with bundled roots: no OpenSSL, and no call into
//! Android's Java trust store.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// The largest asset a headset downloads; past it the load fails rather than
/// exhausting the app's memory.
const DEVICE_MAX_BYTES: usize = 256 << 20;

/// Install the remote-asset fetcher: URL asset paths (`Scene.model` /
/// `Texture.file` on an http(s) locator) download through `client` on
/// `runtime`'s tasks, landing in the asset system's channel-backed future.
/// A body over `max_bytes` fails. A load dropped meanwhile ends its download.
pub fn install_remote_asset_fetcher(
    runtime: tokio::runtime::Handle,
    client: reqwest::Client,
    max_bytes: usize,
) {
    super::set_remote_fetcher(move |url, mut tx| {
        let client = client.clone();
        runtime.spawn(async move {
            let result = tokio::select! {
                result = fetch_asset_bytes(&client, &url, max_bytes) => result,
                () = tx.cancellation() => return,
            };
            let _ = tx.send(result);
        });
    });
}

/// [`install_remote_asset_fetcher`] for a headset shell: downloads and the
/// disk cache in `cache_dir` run on a background thread of their own, below
/// the frame's.
pub fn install_device_remote_assets(cache_dir: PathBuf) -> Result<(), String> {
    // Kept for the process: dropping it would wait on a download's DNS lookup.
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let client = reqwest::Client::builder().build().map_err(|e| e.to_string())?;
    if RUNTIME.get().is_none() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("functor-remote")
            .on_thread_start(crate::jobs::lower_priority)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let _ = RUNTIME.set(runtime);
    }
    let runtime = RUNTIME.get().expect("set above").handle().clone();
    super::remote::set_device(cache_dir, runtime.clone());
    install_remote_asset_fetcher(runtime, client, DEVICE_MAX_BYTES);
    Ok(())
}

/// GET one remote asset. Mirrors the wasm fetch rule: an HTTP error status is a
/// FAILED load — the 404 page's body must not reach the glTF/PNG parser — so
/// the asset system serves the fallback instead.
async fn fetch_asset_bytes(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    // Generous total timeout: big assets on slow links are legitimate, but a
    // stalled endpoint must not leave the asset Loading (fallback) forever
    // with no error event.
    let mut resp = client
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    // Part of a file nobody asked to split must not be kept as the whole.
    if !status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let too_large = || format!("over the {} MB limit for one asset", max_bytes >> 20);
    if resp.content_length().is_some_and(|length| length > max_bytes as u64) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("reading body: {e}"))? {
        if chunk.len() > max_bytes - body.len() {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::http_client::tests::serve_once;

    async fn get(max_bytes: usize, reply: &'static str) -> Result<Vec<u8>, String> {
        let port = serve_once(move |_, _| reply.as_bytes().to_vec());
        let url = format!("http://127.0.0.1:{port}/a.glb");
        fetch_asset_bytes(&reqwest::Client::new(), &url, max_bytes).await
    }

    #[tokio::test]
    async fn returns_the_body() {
        let sized = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nglb-bytes";
        assert_eq!(get(9, sized).await.unwrap(), b"glb-bytes");
    }

    /// The error page must NOT come back as asset bytes (it would be fed to
    /// the glTF parser); an error routes to the fallback asset instead.
    #[tokio::test]
    async fn an_error_status_fails() {
        let reply = "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found";
        assert_eq!(get(99, reply).await.unwrap_err(), "HTTP 404");
        let partial = "HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\n\r\nglTF";
        assert_eq!(get(99, partial).await.unwrap_err(), "HTTP 206");
    }

    #[tokio::test]
    async fn a_body_over_the_limit_fails() {
        // Declared up front, and found out while reading.
        let sized = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nglb-bytes";
        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nglb-b\r\n4\r\nytes\r\n0\r\n\r\n";
        for reply in [sized, chunked] {
            let error = get(8, reply).await.unwrap_err();
            assert!(error.contains("limit"), "{error}");
        }
    }

    #[tokio::test]
    async fn a_body_cut_short_fails() {
        let sized = "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\nglb-bytes";
        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nglb-bytes\r\n";
        for reply in [sized, chunked] {
            let error = get(999, reply).await.unwrap_err();
            assert!(error.starts_with("reading body"), "{error}");
        }
    }
}
