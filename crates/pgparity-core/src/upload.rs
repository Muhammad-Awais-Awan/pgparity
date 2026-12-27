use crate::error::{Error, Result};
use crate::types::RunReport;
use std::fs;
use std::path::Path;

pub fn load_report(path: &Path) -> Result<RunReport> {
    let text = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}

pub fn upload_report(server_url: &str, token: &str, report: &RunReport) -> Result<String> {
    let url = format!("{}/api/runs", server_url.trim_end_matches('/'));
    let client = reqwest::blocking::Client::new();
    let resp = client
        .post(&url)
        .bearer_auth(token)
        .json(report)
        .send()
        .map_err(|e| Error::Http(e.to_string()))?;
    let status = resp.status();
    let body = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(Error::Http(format!("upload failed ({status}): {body}")));
    }
    Ok(body)
}
