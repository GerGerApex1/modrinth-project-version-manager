use std::io::Write;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use console::{Term, style};
use reqwest::Method;
use reqwest::StatusCode;
use reqwest::blocking::{Client, Request, RequestBuilder, Response};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT as USER_AGENT_HEADER};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::models::{ModrinthErrorBody, Project, UpdateVersionPayload, User, Version};

pub const DEFAULT_BASE_URL: &str = "https://api.modrinth.com/v2";
pub const USER_AGENT: &str = "mischelgealon/modrinth-version-cli/0.1.0";
const MAX_RATE_LIMIT_RETRIES: usize = 4;

/// Parsed Modrinth rate-limit response headers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateLimitInfo {
    pub limit: Option<u32>,
    pub remaining: Option<u32>,
    pub reset_secs: Option<u64>,
}

/// Extracts `X-Ratelimit-Limit`, `X-Ratelimit-Remaining`, and `X-Ratelimit-Reset` headers.
pub fn parse_ratelimit_headers(headers: &HeaderMap) -> RateLimitInfo {
    let parse_u32 = |name: &str| -> Option<u32> {
        headers.get(name)?.to_str().ok()?.trim().parse::<u32>().ok()
    };
    let parse_u64 = |name: &str| -> Option<u64> {
        headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok()
    };

    RateLimitInfo {
        limit: parse_u32("x-ratelimit-limit"),
        remaining: parse_u32("x-ratelimit-remaining"),
        reset_secs: parse_u64("x-ratelimit-reset"),
    }
}

/// Synchronous, lightweight Modrinth API v2 client.
pub struct ModrinthClient {
    http: Client,
    base_url: String,
    token: Option<String>,
    rate_limit_until: Mutex<Option<Instant>>,
    /// Minimum sleep granularity (overridable in unit tests for fast rate-limit verification).
    tick_interval: Duration,
}

impl ModrinthClient {
    pub fn new(token: Option<String>) -> Result<Self> {
        Self::with_base_url(DEFAULT_BASE_URL, token)
    }

    pub fn with_base_url(base_url: impl Into<String>, token: Option<String>) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .context("Failed to initialize HTTP client")?;

        let normalized_base = base_url.into().trim_end_matches('/').to_string();
        let clean_token = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Ok(Self {
            http,
            base_url: normalized_base,
            token: clean_token,
            rate_limit_until: Mutex::new(None),
            tick_interval: Duration::from_millis(200),
        })
    }

    #[cfg(test)]
    pub fn with_fast_ticks(mut self) -> Self {
        self.tick_interval = Duration::from_millis(10);
        self
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    /// Constructs a `RequestBuilder` with required Modrinth `User-Agent` and optional `Authorization` headers.
    pub fn request_builder(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        let rel = path.trim_start_matches('/');
        let url = format!("{}/{}", self.base_url, rel);

        let mut builder = self
            .http
            .request(method, &url)
            .header(USER_AGENT_HEADER, HeaderValue::from_static(USER_AGENT));

        if let Some(ref token) = self.token {
            let auth_val = HeaderValue::from_str(token)
                .map_err(|_| anyhow!("Token contains invalid HTTP header characters"))?;
            builder = builder.header(AUTHORIZATION, auth_val);
        }

        Ok(builder)
    }

    /// Builds a concrete `Request` with `User-Agent`, `Authorization`, query params, and optional JSON body.
    pub fn build_request<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        json_body: Option<&B>,
    ) -> Result<Request> {
        let mut builder = self.request_builder(method, path)?;
        if !query.is_empty() {
            builder = builder.query(query);
        }
        if let Some(body) = json_body {
            builder = builder.json(body);
        }
        builder.build().context("Failed to construct HTTP request")
    }

    /// Waits with an inline spinner if a previous response reported `X-Ratelimit-Remaining: 0`.
    fn wait_if_exhausted(&self) {
        let maybe_deadline = self.rate_limit_until.lock().ok().and_then(|guard| *guard);
        if let Some(deadline) = maybe_deadline {
            let now = Instant::now();
            if deadline > now {
                let remaining = deadline.duration_since(now);
                self.pause_with_spinner(
                    remaining,
                    "Modrinth rate limit reached (X-Ratelimit-Remaining: 0)",
                );
            }
            if let Ok(mut guard) = self.rate_limit_until.lock() {
                *guard = None;
            }
        }
    }

    /// Displays a clean inline spinner/countdown on stderr while waiting for the rate-limit window to reset.
    fn pause_with_spinner(&self, duration: Duration, reason: &str) {
        const FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let term = Term::stderr();
        let start = Instant::now();
        let mut frame_idx = 0usize;

        while start.elapsed() < duration {
            let left = duration.saturating_sub(start.elapsed());
            let secs_left = left.as_secs() + u64::from(left.subsec_millis() > 0);
            let spinner = FRAMES[frame_idx % FRAMES.len()];
            let _ = term.clear_line();
            let _ = write!(
                &term,
                "\r{} {} — pausing {}s before continuing...",
                style(spinner).yellow().bold(),
                style(reason).yellow(),
                style(secs_left).bold()
            );
            let _ = term.flush();

            let sleep_for = self.tick_interval.min(left);
            if sleep_for.is_zero() {
                break;
            }
            thread::sleep(sleep_for);
            frame_idx += 1;
        }

        let _ = term.clear_line();
        let _ = write!(&term, "\r");
        let _ = term.flush();
    }

    /// Executes a request with automatic rate-limit tracking, `429` retry, and structured error mapping.
    fn send_with_retry<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        json_body: Option<&B>,
        action_context: &str,
    ) -> Result<Response> {
        let mut attempt = 0usize;

        loop {
            self.wait_if_exhausted();

            let request = self.build_request(method.clone(), path, query, json_body)?;
            let response = self.http.execute(request).with_context(|| {
                format!("Network error while trying to {action_context} (check your internet connection)")
            })?;

            let rl = parse_ratelimit_headers(response.headers());
            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt >= MAX_RATE_LIMIT_RETRIES {
                    bail!(
                        "429 Too Many Requests: Modrinth rate limit exceeded after {} retries while trying to {}.",
                        MAX_RATE_LIMIT_RETRIES,
                        action_context
                    );
                }
                attempt += 1;
                let wait_secs = rl.reset_secs.unwrap_or(5).max(1);
                self.pause_with_spinner(
                    Duration::from_secs(wait_secs),
                    "429 Too Many Requests from Modrinth API",
                );
                continue;
            }

            if rl.remaining == Some(0) {
                let reset_secs = rl.reset_secs.unwrap_or(1).max(1);
                if let Ok(mut guard) = self.rate_limit_until.lock() {
                    *guard = Some(Instant::now() + Duration::from_secs(reset_secs));
                }
            }

            if status.is_success() {
                return Ok(response);
            }

            return Err(Self::format_api_error(response, &method, action_context));
        }
    }

    fn format_api_error(
        response: Response,
        method: &Method,
        action_context: &str,
    ) -> anyhow::Error {
        let status = response.status();
        let raw_body = response.text().unwrap_or_default();
        let parsed_desc = serde_json::from_str::<ModrinthErrorBody>(&raw_body)
            .ok()
            .and_then(|b| b.description.or(Some(b.error)))
            .or_else(|| {
                let trimmed = raw_body.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            });

        let detail_suffix = parsed_desc
            .map(|d| format!(" (Modrinth: {d})"))
            .unwrap_or_default();

        match status {
            StatusCode::UNAUTHORIZED => {
                let scope_hint = match *method {
                    Method::DELETE => {
                        "Ensure your Personal Access Token is valid and includes the `VERSION_DELETE` scope."
                    }
                    Method::PATCH | Method::POST => {
                        "Ensure your Personal Access Token is valid and includes the `VERSION_WRITE` scope."
                    }
                    _ => {
                        "Run `mr-cli auth login` or set `MODRINTH_TOKEN` with a valid PAT (`USER_READ` / `PROJECT_READ`)."
                    }
                };
                anyhow!(
                    "401 Unauthorized while trying to {action_context}.{detail_suffix}\n  Hint: {scope_hint}"
                )
            }
            StatusCode::FORBIDDEN => anyhow!(
                "403 Forbidden while trying to {action_context}: You do not have permission to modify this project or version.{detail_suffix}"
            ),
            StatusCode::NOT_FOUND => anyhow!(
                "404 Not Found while trying to {action_context}: Check that the project slug/ID or version ID exists and that you have access to it.{detail_suffix}"
            ),
            StatusCode::GONE => anyhow!(
                "410 Gone while trying to {action_context}: This Modrinth API resource or version is permanently unavailable.{detail_suffix}"
            ),
            _ => anyhow!(
                "Modrinth API returned HTTP {} while trying to {action_context}.{detail_suffix}",
                status
            ),
        }
    }

    fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        action_context: &str,
    ) -> Result<T> {
        let response = self.send_with_retry::<()>(method, path, query, None, action_context)?;
        response.json::<T>().with_context(|| {
            format!("Failed to parse Modrinth API response when trying to {action_context}")
        })
    }

    fn validate_segment<'a>(value: &'a str, label: &str) -> Result<&'a str> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            bail!("{label} cannot be empty.");
        }
        if trimmed.contains('/') || trimmed.contains('?') || trimmed.contains('#') {
            bail!("Invalid {label} '{trimmed}': must not contain '/', '?', or '#'.");
        }
        Ok(trimmed)
    }

    /// `GET /v2/user` — Retrieves the currently authenticated user.
    pub fn get_authenticated_user(&self) -> Result<User> {
        self.send_json(Method::GET, "user", &[], "fetch authenticated user")
    }

    /// `GET /v2/user/{id}/projects` — Lists all projects belonging to a user.
    pub fn get_user_projects(&self, user_id: &str) -> Result<Vec<Project>> {
        let uid = Self::validate_segment(user_id, "user ID")?;
        let path = format!("user/{uid}/projects");
        self.send_json(
            Method::GET,
            &path,
            &[],
            &format!("fetch projects for user '{uid}'"),
        )
    }

    /// `GET /v2/project/{id|slug}` — Retrieves metadata for a single project.
    pub fn get_project(&self, slug_or_id: &str) -> Result<Project> {
        let pid = Self::validate_segment(slug_or_id, "project slug or ID")?;
        let path = format!("project/{pid}");
        self.send_json(Method::GET, &path, &[], &format!("fetch project '{pid}'"))
    }

    /// `GET /v2/project/{id|slug}/version` — Lists versions for a project.
    pub fn list_project_versions(
        &self,
        slug_or_id: &str,
        loader: Option<&str>,
        game_version: Option<&str>,
        include_changelog: bool,
    ) -> Result<Vec<Version>> {
        let pid = Self::validate_segment(slug_or_id, "project slug or ID")?;
        let path = format!("project/{pid}/version");
        let mut query: Vec<(&str, String)> = vec![(
            "include_changelog",
            if include_changelog { "true" } else { "false" }.to_string(),
        )];

        if let Some(l) = loader.map(str::trim).filter(|s| !s.is_empty()) {
            query.push(("loaders", serde_json::to_string(&[l])?));
        }
        if let Some(gv) = game_version.map(str::trim).filter(|s| !s.is_empty()) {
            query.push(("game_versions", serde_json::to_string(&[gv])?));
        }

        self.send_json(
            Method::GET,
            &path,
            &query,
            &format!("list versions for project '{pid}'"),
        )
    }

    /// `GET /v2/version/{id}` — Fetches full details (including changelog and file hashes) for a version.
    pub fn get_version(&self, version_id: &str) -> Result<Version> {
        let vid = Self::validate_segment(version_id, "version ID")?;
        let path = format!("version/{vid}");
        self.send_json(Method::GET, &path, &[], &format!("fetch version '{vid}'"))
    }

    /// `PATCH /v2/version/{id}` — Modifies an existing version (`204 No Content`).
    pub fn update_version(&self, version_id: &str, payload: &UpdateVersionPayload) -> Result<()> {
        let vid = Self::validate_segment(version_id, "version ID")?;
        let path = format!("version/{vid}");
        let _ = self.send_with_retry(
            Method::PATCH,
            &path,
            &[],
            Some(payload),
            &format!("update version '{vid}'"),
        )?;
        Ok(())
    }

    /// `DELETE /v2/version/{id}` — Permanently deletes a version (`204 No Content`).
    pub fn delete_version(&self, version_id: &str) -> Result<()> {
        let vid = Self::validate_segment(version_id, "version ID")?;
        let path = format!("version/{vid}");
        let _ = self.send_with_retry::<()>(
            Method::DELETE,
            &path,
            &[],
            None,
            &format!("delete version '{vid}'"),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn request_headers_include_descriptive_user_agent_and_authorization() {
        let client = ModrinthClient::with_base_url(
            "https://api.modrinth.com/v2",
            Some("mrp_test_pat_123".into()),
        )
        .expect("client init");

        let req = client
            .build_request::<()>(
                Method::GET,
                "user",
                &[("include_changelog", "false".to_string())],
                None,
            )
            .expect("build request");

        // Verify User-Agent matches `<github_or_handle>/modrinth-version-cli/0.1.0`
        let ua = req
            .headers()
            .get(USER_AGENT_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("User-Agent header present");
        assert_eq!(ua, USER_AGENT);
        assert!(ua.ends_with("/modrinth-version-cli/0.1.0"));
        assert!(ua.split('/').count() == 3);

        // Verify Authorization header carries exact PAT
        let auth = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .expect("Authorization header present");
        assert_eq!(auth, "mrp_test_pat_123");
        assert_eq!(
            req.url().as_str(),
            "https://api.modrinth.com/v2/user?include_changelog=false"
        );
    }

    #[test]
    fn unauthenticated_request_omits_authorization_header() {
        let client = ModrinthClient::with_base_url("https://api.modrinth.com/v2", None)
            .expect("client init");
        let req = client
            .build_request::<()>(Method::GET, "project/sodium/version", &[], None)
            .expect("build request");

        assert!(req.headers().get(USER_AGENT_HEADER).is_some());
        assert!(req.headers().get(AUTHORIZATION).is_none());
    }

    #[test]
    fn parses_modrinth_ratelimit_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-limit", HeaderValue::from_static("300"));
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        headers.insert("x-ratelimit-reset", HeaderValue::from_static("12"));

        let info = parse_ratelimit_headers(&headers);
        assert_eq!(
            info,
            RateLimitInfo {
                limit: Some(300),
                remaining: Some(0),
                reset_secs: Some(12),
            }
        );
    }

    #[test]
    fn handles_429_retry_and_401_scope_hint_against_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");

        let server = thread::spawn(move || {
            // 1st request: return 429 Too Many Requests with X-Ratelimit-Reset: 1
            let (mut stream1, _) = listener.accept().expect("accept 1");
            let mut buf1 = [0u8; 1024];
            let n1 = stream1.read(&mut buf1).expect("read 1");
            let req_text1 = String::from_utf8_lossy(&buf1[..n1]).to_lowercase();
            assert!(req_text1.contains("user-agent: mischelgealon/modrinth-version-cli/0.1.0"));
            assert!(req_text1.contains("authorization: mrp_secret"));

            let resp1 = "HTTP/1.1 429 Too Many Requests\r\n\
                         X-Ratelimit-Limit: 300\r\n\
                         X-Ratelimit-Remaining: 0\r\n\
                         X-Ratelimit-Reset: 1\r\n\
                         Content-Length: 0\r\n\
                         Connection: close\r\n\r\n";
            stream1.write_all(resp1.as_bytes()).expect("write 1");

            // 2nd request (automatic retry): return 204 No Content
            let (mut stream2, _) = listener.accept().expect("accept 2");
            let mut buf2 = [0u8; 1024];
            let _ = stream2.read(&mut buf2).expect("read 2");
            let resp2 = "HTTP/1.1 204 No Content\r\n\
                         X-Ratelimit-Limit: 300\r\n\
                         X-Ratelimit-Remaining: 299\r\n\
                         X-Ratelimit-Reset: 59\r\n\
                         Connection: close\r\n\r\n";
            stream2.write_all(resp2.as_bytes()).expect("write 2");

            // 3rd request: return 401 Unauthorized on DELETE to verify VERSION_DELETE hint
            let (mut stream3, _) = listener.accept().expect("accept 3");
            let mut buf3 = [0u8; 1024];
            let _ = stream3.read(&mut buf3).expect("read 3");
            let body3 = r#"{"error":"unauthorized","description":"Invalid scopes"}"#;
            let resp3 = format!(
                "HTTP/1.1 401 Unauthorized\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{}",
                body3.len(),
                body3
            );
            stream3.write_all(resp3.as_bytes()).expect("write 3");
        });

        let client = ModrinthClient::with_base_url(
            format!("http://{addr}/v2"),
            Some("mrp_secret".to_string()),
        )
        .expect("client")
        .with_fast_ticks();

        // First call encounters 429, pauses cleanly, retries, and succeeds with 204
        client.delete_version("AbCdEf12").expect("retry succeeds");

        // Second call encounters 401 and surfaces readable VERSION_DELETE scope error
        let err = client
            .delete_version("DeadBeef")
            .expect_err("401 returns error");
        let msg = format!("{err:#}");
        assert!(msg.contains("401 Unauthorized"));
        assert!(msg.contains("VERSION_DELETE"));
        assert!(msg.contains("Invalid scopes"));

        server.join().expect("server thread");
    }
}
