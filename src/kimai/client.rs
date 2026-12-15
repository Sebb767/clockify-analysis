use reqwest::{Client, RequestBuilder, Response, StatusCode};

#[derive(Debug)]
pub enum KimaiError {
    Http(reqwest::Error),
    Status { status: StatusCode, body: String },
}

impl std::fmt::Display for KimaiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KimaiError::Http(e) => write!(f, "Kimai request failed: {e}"),
            KimaiError::Status { status, body } => {
                write!(f, "Kimai API returned {status}")?;
                if !body.is_empty() {
                    write!(f, ": {body}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for KimaiError {}

impl From<reqwest::Error> for KimaiError {
    fn from(e: reqwest::Error) -> Self {
        KimaiError::Http(e)
    }
}

pub struct KimaiClient {
    http: Client,
    /// Instance URL without trailing slash, e.g. `https://kimai.example.com`.
    base_url: String,
    token: String,
}

impl KimaiClient {
    pub fn new(base_url: &str, token: String) -> Self {
        Self {
            http: Client::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.base_url)
    }

    pub async fn get(&self, path: &str) -> Result<Response, KimaiError> {
        self.send(self.http.get(self.url(path))).await
    }

    pub async fn post<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<Response, KimaiError> {
        self.send(self.http.post(self.url(path)).json(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Response, KimaiError> {
        self.send(self.http.delete(self.url(path))).await
    }

    /// Non-success responses are turned into errors instead of being decoded.
    async fn send(&self, request: RequestBuilder) -> Result<Response, KimaiError> {
        let response = request
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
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
        Err(KimaiError::Status { status, body })
    }
}
