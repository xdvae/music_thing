//! One shared HTTP client.

use std::sync::OnceLock;
use std::time::Duration;

pub const UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .user_agent(UA)
            .build()
            .into()
    })
}

/// For audio downloads: no overall time limit (a song can take a while on a
/// slow connection), but give up if the server stops answering.
pub fn media_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_body(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(15)))
            .user_agent(UA)
            .build()
            .into()
    })
}
