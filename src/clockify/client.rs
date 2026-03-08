use reqwest::{Client, Response};

const BASE_URL: &str = "https://api.clockify.me/api/v1";
const REPORTS_BASE_URL: &str = "https://reports.api.clockify.me/v1";

pub struct ClockifyClient {
    http: Client,
    api_key: String,
}

impl ClockifyClient {
    pub fn new(api_key: String) -> Self {
        Self {
            http: Client::new(),
            api_key,
        }
    }

    pub async fn get(&self, path: &str) -> reqwest::Result<Response> {
        self.http
            .get(format!("{BASE_URL}{path}"))
            .header("X-Api-Key", &self.api_key)
            .send()
            .await
    }

    pub async fn post<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> reqwest::Result<Response> {
        self.http
            .post(format!("{BASE_URL}{path}"))
            .header("X-Api-Key", &self.api_key)
            .json(body)
            .send()
            .await
    }

    pub async fn post_reports<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> reqwest::Result<Response> {
        self.http
            .post(format!("{REPORTS_BASE_URL}{path}"))
            .header("X-Api-Key", &self.api_key)
            .json(body)
            .send()
            .await
    }
}
