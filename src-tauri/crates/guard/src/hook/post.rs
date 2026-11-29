//! The HTTP call from a hook to the running app.

use std::time::Duration;

use anyhow::{anyhow, bail};
use serde::Deserialize;

#[derive(Deserialize, Default)]
struct GuardReply {
    #[serde(default)]
    allow: bool,
    #[serde(default)]
    message: String,
}

/// Posts the request body to the app at `base` and returns its `(allow, message)` decision.
pub(super) fn post_guard(base: &str, body: &[u8]) -> anyhow::Result<(bool, String)> {
    let url = format!("{}/api/guardrail", base.trim_end_matches('/'));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .into();
    let res = match agent.post(&url).header("Content-Type", "application/json").send(body) {
        Ok(res) => res,
        Err(ureq::Error::StatusCode(code)) => bail!("status {code}"),
        Err(e) => return Err(anyhow!("{e}")),
    };
    if res.status().as_u16() != 200 {
        bail!("status {}", res.status().as_u16());
    }
    let mut de = serde_json::Deserializer::from_reader(res.into_body().into_reader());
    let payload = GuardReply::deserialize(&mut de)?;
    Ok((payload.allow, payload.message))
}
