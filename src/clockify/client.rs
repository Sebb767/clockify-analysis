use std::time::Duration;

use reqwest::{Client, RequestBuilder, Response, StatusCode};

const BASE_URL: &str = "https://api.clockify.me/api/v1";
const REPORTS_BASE_URL: &str = "https://reports.api.clockify.me/v1";

/// Retries on HTTP 429 before giving up.
const MAX_RETRIES: u32 = 5;
/// A server-requested wait longer than this is not waited out (e.g. hourly free-plan limit).
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum ApiError {
    Http(reqwest::Error),
    RateLimited {
        retry_after: Option<Duration>,
        message: Option<String>,
    },
    Status {
        status: StatusCode,
        body: String,
    },
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Http(e) => write!(f, "HTTP request failed: {e}"),
            ApiError::RateLimited {
                retry_after,
                message,
            } => {
                write!(f, "Clockify API rate limit exceeded (HTTP 429)")?;
                if let Some(d) = retry_after {
                    write!(f, ", retry after {}s", d.as_secs())?;
                }
                match message {
                    Some(m) => write!(f, ": {m}"),
                    None => Ok(()),
                }
            }
            ApiError::Status { status, body } => {
                write!(f, "Clockify API returned {status}")?;
                if !body.is_empty() {
                    write!(f, ": {body}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ApiError {}

impl From<reqwest::Error> for ApiError {
    fn from(e: reqwest::Error) -> Self {
        ApiError::Http(e)
    }
}

/// How cached data is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Cached data is ignored (fresh responses are still cached).
    Off,
    /// Cached data is served while valid.
    Normal,
    /// Cached data is served regardless of its age; only missing data is fetched.
    Forced,
}

pub struct ClockifyClient {
    http: Client,
    api_key: String,
    cache_mode: CacheMode,
    cache_scope: String,
}

impl ClockifyClient {
    pub fn new(api_key: String, cache_mode: CacheMode) -> Self {
        let cache_scope = crate::cache::scope_for_api_key(&api_key);
        crate::cache::clear(&cache_scope, crate::cache::LEGACY_TIME_ENTRIES);
        Self {
            http: Client::new(),
            cache_scope,
            api_key,
            cache_mode,
        }
    }

    /// Whether cached responses may be read. Fresh responses are cached either way.
    pub fn use_cache(&self) -> bool {
        self.cache_mode != CacheMode::Off
    }

    /// Whether cached data is served regardless of its age (`--cached`).
    pub fn force_cache(&self) -> bool {
        self.cache_mode == CacheMode::Forced
    }

    /// Cache namespace derived from the API key in use.
    pub fn cache_scope(&self) -> &str {
        &self.cache_scope
    }

    pub async fn get(&self, path: &str) -> Result<Response, ApiError> {
        self.send(self.http.get(format!("{BASE_URL}{path}"))).await
    }

    pub async fn post<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Response, ApiError> {
        self.send(self.http.post(format!("{BASE_URL}{path}")).json(body))
            .await
    }

    pub async fn put<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Response, ApiError> {
        self.send(self.http.put(format!("{BASE_URL}{path}")).json(body))
            .await
    }

    pub async fn post_reports<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Response, ApiError> {
        self.send(
            self.http
                .post(format!("{REPORTS_BASE_URL}{path}"))
                .json(body),
        )
        .await
    }

    /// Sends the request, retrying with backoff on HTTP 429.
    /// Non-success responses are turned into errors instead of being decoded.
    async fn send(&self, request: RequestBuilder) -> Result<Response, ApiError> {
        let request = request.header("X-Api-Key", &self.api_key);
        let mut attempt = 0;
        loop {
            let response = request
                .try_clone()
                .expect("request bodies are always buffered JSON")
                .send()
                .await?;
            let status = response.status();

            if status.is_success() {
                return Ok(response);
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = parse_retry_after(&response);
                let message = response
                    .json::<RateLimitBody>()
                    .await
                    .ok()
                    .and_then(|b| b.custom_message.or(b.message));
                // The free-plan limit is hourly; retrying only burns more quota.
                let hourly = message.as_deref().is_some_and(|m| m.contains("per hour"));
                let wait = retry_after.unwrap_or(Duration::from_secs(1 << attempt));
                if hourly || attempt >= MAX_RETRIES || wait > MAX_WAIT {
                    return Err(ApiError::RateLimited {
                        retry_after,
                        message,
                    });
                }
                attempt += 1;
                eprintln!(
                    "Rate limited by Clockify, retrying in {}s ({attempt}/{MAX_RETRIES})...",
                    wait.as_secs()
                );
                tokio::time::sleep(wait).await;
                continue;
            }

            let mut body = response.text().await.unwrap_or_default();
            if body.len() > 500 {
                let cut = (0..=500)
                    .rev()
                    .find(|&i| body.is_char_boundary(i))
                    .unwrap_or(0);
                body.truncate(cut);
                body.push('…');
            }
            return Err(ApiError::Status { status, body });
        }
    }
}

#[derive(serde::Deserialize)]
struct RateLimitBody {
    message: Option<String>,
    #[serde(rename = "customMessage")]
    custom_message: Option<String>,
}

/// Parses `Retry-After` given in seconds (the HTTP-date form is ignored).
fn parse_retry_after(response: &Response) -> Option<Duration> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}
