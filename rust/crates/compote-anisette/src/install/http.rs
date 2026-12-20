//! HTTPS fetches of the restore image by exact byte ranges, as swift-anisette's
//! `AnisetteHTTPClient.live` makes them: HTTPS only, `206` with the expected
//! `Content-Range`, bodies bounded before they are buffered, transient failures retried.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::error::{Error, Result};

const DEFAULT_LIMIT: usize = 64 << 20;
const RETRY_BACKOFF: [Duration; 2] = [Duration::from_millis(250), Duration::from_millis(750)];

/// Fetches a whole resource (`range == None`) or an exact half-open byte range.
#[derive(Clone)]
pub(crate) struct HttpClient {
    agent: ureq::Agent,
    downloaded: Arc<AtomicU64>,
    requests: Arc<AtomicU64>,
}

enum Failure {
    Retryable(Error),
    Fatal(Error),
}

impl HttpClient {
    pub fn new() -> Self {
        let mut roots: Vec<ureq::tls::Certificate<'static>> =
            webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
                .collect();
        for item in ureq::tls::parse_pem(include_bytes!("../apple-roots.pem")).flatten() {
            if let ureq::tls::PemItem::Certificate(certificate) = item {
                roots.push(certificate.to_owned());
            }
        }
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::Specific(Arc::new(roots)))
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            downloaded: Arc::default(),
            requests: Arc::default(),
        }
    }

    /// Bytes of response bodies received so far.
    pub fn downloaded(&self) -> u64 {
        self.downloaded.load(Ordering::Relaxed)
    }

    /// HTTP requests sent so far, retries included.
    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }

    pub fn fetch(&self, url: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>> {
        if let Some((start, end)) = range {
            if end < start {
                return Err(failure(url, "invalid byte range"));
            }
            if end == start {
                return Ok(vec![]);
            }
        }
        let mut delays = RETRY_BACKOFF.iter();
        loop {
            match self.attempt(url, range) {
                Ok(data) => return Ok(data),
                Err(Failure::Fatal(error)) => return Err(error),
                Err(Failure::Retryable(error)) => match delays.next() {
                    Some(delay) => std::thread::sleep(*delay),
                    None => return Err(error),
                },
            }
        }
    }

    fn attempt(&self, url: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>, Failure> {
        let limit = range.map_or(DEFAULT_LIMIT, |(start, end)| (end - start) as usize);
        let mut request = self
            .agent
            .get(url)
            .header("User-Agent", "Mozilla/5.0")
            .header("Accept-Encoding", "identity");
        if let Some((start, end)) = range {
            request = request.header("Range", range_header(start, end));
        }
        self.requests.fetch_add(1, Ordering::Relaxed);
        let mut response = request.call().map_err(|error| {
            let retryable = matches!(
                error,
                ureq::Error::Io(_)
                    | ureq::Error::Timeout(_)
                    | ureq::Error::HostNotFound
                    | ureq::Error::ConnectionFailed
            );
            let error = failure(url, &error.to_string());
            if retryable {
                Failure::Retryable(error)
            } else {
                Failure::Fatal(error)
            }
        })?;
        let status = response.status().as_u16();
        if matches!(status, 429 | 500 | 502 | 503 | 504) {
            return Err(Failure::Retryable(failure(url, &format!("HTTP {status}"))));
        }
        let length = response
            .headers()
            .get("Content-Length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        let content_range = response
            .headers()
            .get("Content-Range")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        validate(url, status, range, content_range.as_deref(), length, limit)
            .map_err(Failure::Fatal)?;
        let mut data = Vec::with_capacity(length.map_or(0, |l| l as usize));
        let read = response
            .body_mut()
            .as_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut data);
        self.downloaded
            .fetch_add(data.len() as u64, Ordering::Relaxed);
        if let Err(error) = read {
            return Err(Failure::Retryable(failure(url, &error.to_string())));
        }
        if data.len() > limit {
            return Err(Failure::Fatal(failure(
                url,
                &format!("the body exceeded {limit} bytes"),
            )));
        }
        if range.is_some() && data.len() != limit {
            return Err(Failure::Retryable(failure(
                url,
                &format!("received {} of {limit} bytes", data.len()),
            )));
        }
        Ok(data)
    }
}

pub(crate) fn range_header(start: u64, end: u64) -> String {
    format!("bytes={start}-{}", end - 1)
}

fn failure(url: &str, reason: &str) -> Error {
    let name = url.rsplit('/').next().unwrap_or(url);
    Error::new(format!("Cannot download {name}: {reason}"))
}

fn validate(
    url: &str,
    status: u16,
    range: Option<(u64, u64)>,
    content_range: Option<&str>,
    length: Option<u64>,
    limit: usize,
) -> Result<()> {
    let Some((start, end)) = range else {
        if status != 200 {
            return Err(failure(url, &format!("HTTP {status}")));
        }
        if let Some(length) = length.filter(|l| *l > limit as u64) {
            return Err(failure(
                url,
                &format!("the server announced {length} bytes, over the {limit}-byte limit"),
            ));
        }
        return Ok(());
    };
    if status != 206 {
        return Err(failure(
            url,
            &format!("HTTP {status} instead of 206 for a range request"),
        ));
    }
    let expected = format!("bytes {start}-{}/", end - 1);
    if !content_range.is_some_and(|actual| actual.starts_with(&expected)) {
        return Err(failure(
            url,
            &format!(
                "Content-Range was {}, expected {expected}*",
                content_range.unwrap_or("missing")
            ),
        ));
    }
    if let Some(length) = length.filter(|l| *l != limit as u64) {
        return Err(failure(
            url,
            &format!("the server announced {length} bytes for a {limit}-byte range"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://example.com/a/Restore.ipsw";

    #[test]
    fn a_range_is_an_inclusive_http_range() {
        assert_eq!(range_header(0, 1), "bytes=0-0");
        assert_eq!(range_header(100, 200), "bytes=100-199");
    }

    #[test]
    fn a_range_response_must_be_206_with_the_requested_content_range() {
        let range = Some((100, 200));
        assert!(validate(URL, 206, range, Some("bytes 100-199/5000"), Some(100), 100).is_ok());
        assert!(validate(URL, 206, range, Some("bytes 100-199/5000"), None, 100).is_ok());
        let error = validate(URL, 200, range, None, Some(5000), 100).unwrap_err();
        assert!(error.to_string().contains("instead of 206"), "{error}");
        let error = validate(URL, 206, range, Some("bytes 0-99/5000"), Some(100), 100).unwrap_err();
        assert!(error.to_string().contains("Content-Range"), "{error}");
        assert!(validate(URL, 206, range, None, Some(100), 100).is_err());
        assert!(validate(URL, 206, range, Some("bytes 100-199/5000"), Some(99), 100).is_err());
    }

    #[test]
    fn a_whole_response_must_be_200_and_within_the_limit() {
        assert!(validate(URL, 200, None, None, Some(10), 64).is_ok());
        assert!(validate(URL, 404, None, None, None, 64).is_err());
        assert!(validate(URL, 200, None, None, Some(65), 64).is_err());
    }
}
