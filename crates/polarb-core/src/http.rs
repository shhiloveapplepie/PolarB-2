//! Tiny blocking HTTP layer over `ureq` (rustls + ring), shared by all services.

use anyhow::{anyhow, Context, Result};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

use crate::util::APP_USER_AGENT;

#[derive(Clone)]
pub struct Http {
    agent: ureq::Agent,
}

pub type Headers = Vec<(String, String)>;

pub fn h(key: &str, value: impl Into<String>) -> (String, String) {
    (key.to_string(), value.into())
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Http {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(25))
            .timeout_write(Duration::from_secs(25))
            .timeout(Duration::from_secs(35))
            .redirects(5)
            .user_agent(APP_USER_AGENT)
            .build();
        Self { agent }
    }

    fn request(&self, method: &str, url: &str, headers: &[(String, String)]) -> ureq::Request {
        let mut request = match method {
            "POST" => self.agent.post(url),
            "PUT" => self.agent.put(url),
            _ => self.agent.get(url),
        };
        for (key, value) in headers {
            request = request.set(key, value);
        }
        request
    }

    fn describe(err: ureq::Error, context: &str) -> anyhow::Error {
        match err {
            ureq::Error::Status(code, response) => {
                let body = response.into_string().unwrap_or_default();
                let snippet: String = body.chars().take(240).collect();
                if snippet.trim().is_empty() {
                    anyhow!("{context} (HTTP {code})")
                } else {
                    anyhow!("{context} (HTTP {code}): {}", snippet.trim())
                }
            }
            ureq::Error::Transport(transport) => anyhow!("{context}: {transport}"),
        }
    }

    pub fn get_text(&self, url: &str, headers: &[(String, String)]) -> Result<String> {
        let response = self
            .request("GET", url, headers)
            .call()
            .map_err(|e| Self::describe(e, "Request failed"))?;
        response.into_string().context("Could not read response")
    }

    pub fn get_json(&self, url: &str, headers: &[(String, String)]) -> Result<Value> {
        let response = self
            .request("GET", url, headers)
            .call()
            .map_err(|e| Self::describe(e, "Request failed"))?;
        response
            .into_json::<Value>()
            .with_context(|| format!("Invalid JSON from {}", host_of(url)))
    }

    pub fn get_bytes(&self, url: &str, headers: &[(String, String)]) -> Result<Vec<u8>> {
        let response = self
            .request("GET", url, headers)
            .call()
            .map_err(|e| Self::describe(e, "Download failed"))?;
        let mut bytes = Vec::new();
        response
            .into_reader()
            .read_to_end(&mut bytes)
            .context("Could not read downloaded bytes")?;
        Ok(bytes)
    }

    pub fn post_json(&self, url: &str, headers: &[(String, String)], body: &Value) -> Result<Value> {
        let mut all = vec![h("Content-Type", "application/json"), h("Accept", "application/json")];
        all.extend(headers.iter().cloned());
        let response = self
            .request("POST", url, &all)
            .send_json(body.clone())
            .map_err(|e| Self::describe(e, "Request failed"))?;
        parse_json_response(response, url)
    }

    /// Like `post_json`, but accepts an empty success response (e.g. a bridge
    /// returning `204 No Content`). Returns `Value::Null` when the body is empty.
    pub fn post_json_lenient(&self, url: &str, headers: &[(String, String)], body: &Value) -> Result<Value> {
        let mut all = vec![h("Content-Type", "application/json"), h("Accept", "application/json")];
        all.extend(headers.iter().cloned());
        let response = self
            .request("POST", url, &all)
            .send_json(body.clone())
            .map_err(|e| Self::describe(e, "Request failed"))?;
        let text = response.into_string().context("Could not read response")?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|_| {
            let snippet: String = text.chars().take(180).collect();
            anyhow!("Invalid JSON from {}: {}", host_of(url), snippet.trim())
        })
    }

    pub fn post_form(&self, url: &str, headers: &[(String, String)], form: &[(String, String)]) -> Result<Value> {
        let mut all = vec![h("Content-Type", "application/x-www-form-urlencoded")];
        all.extend(headers.iter().cloned());
        let body: String = form
            .iter()
            .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let response = self
            .request("POST", url, &all)
            .send_string(&body)
            .map_err(|e| Self::describe(e, "Request failed"))?;
        parse_json_response(response, url)
    }

    /// Minimal multipart upload for one file field plus text fields.
    pub fn post_multipart(
        &self,
        url: &str,
        headers: &[(String, String)],
        fields: &[(String, String)],
        file_field: &str,
        file_name: &str,
        file_mime: &str,
        file_bytes: &[u8],
    ) -> Result<Value> {
        let boundary = format!("----PolarBBoundary{}", crate::util::now_unix());
        let mut body: Vec<u8> = Vec::with_capacity(file_bytes.len() + 1024);
        for (key, value) in fields {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{key}\"\r\n\r\n").as_bytes(),
            );
            body.extend_from_slice(value.as_bytes());
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{file_field}\"; filename=\"{file_name}\"\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(format!("Content-Type: {file_mime}\r\n\r\n").as_bytes());
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let mut all = vec![h("Content-Type", format!("multipart/form-data; boundary={boundary}"))];
        all.extend(headers.iter().cloned());
        let response = self
            .request("POST", url, &all)
            .send_bytes(&body)
            .map_err(|e| Self::describe(e, "Upload failed"))?;
        parse_json_response(response, url)
    }
}

fn parse_json_response(response: ureq::Response, url: &str) -> Result<Value> {
    let text = response.into_string().context("Could not read response")?;
    serde_json::from_str(&text).map_err(|_| {
        let snippet: String = text.chars().take(180).collect();
        anyhow!(
            "Invalid JSON from {}: {}",
            host_of(url),
            snippet.trim()
        )
    })
}

fn host_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(url)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_parsing() {
        assert_eq!(host_of("https://music.youtube.com/youtubei/v1/search"), "music.youtube.com");
    }
}
