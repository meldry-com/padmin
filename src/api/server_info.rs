use crate::api::client::*;
use crate::types::*;
use crate::utils::error::HttpError;

#[derive(serde::Deserialize)]
pub struct AdminSnapshot {
    readiness: Readiness,
    federation_enabled: bool,
    private_room_creation: Option<bool>,
}

#[derive(serde::Deserialize)]
struct Readiness {
    ready: bool,
    startup_complete: bool,
    shutting_down: bool,
    database: String,
    supervised_workers_healthy: bool,
    outbound_worker: OutboundWorker,
}

#[derive(serde::Deserialize)]
struct OutboundWorker {
    ready: bool,
    restart_count: u64,
}

impl AdminSnapshot {
    pub fn summary(&self) -> String {
        let state = &self.readiness;
        let worker = &state.outbound_worker;
        let status = if state.shutting_down {
            "Shutting down"
        } else if !state.startup_complete {
            "Starting"
        } else if state.ready {
            "Ready"
        } else {
            "Not ready"
        };
        format!(
            "Server: {status}\nDatabase: {}\nBackground workers healthy: {}\nOutbound worker ready: {} (restarts: {})\nFederation enabled: {}\nPrivate room creation policy: {}",
            state.database,
            state.supervised_workers_healthy,
            worker.ready,
            worker.restart_count,
            self.federation_enabled,
            self.private_room_creation
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unknown".into())
        )
    }
}

const ROOM_POLICY: &str = "/_palpo/admin/v1/room-creation-policy";

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct RoomPolicy {
    pub mode: String,
    pub private_room_creation: bool,
    pub configured_private_room_creation: bool,
    pub allow_encryption: bool,
    revision: i64,
}

impl RoomPolicy {
    pub fn requires_private(&self, mode: &str) -> Result<bool, HttpError> {
        let enabled = match mode {
            "inherit" => self.configured_private_room_creation,
            "private" => true,
            "standard" => false,
            _ => return Err(HttpError::message("Unknown room creation mode")),
        };
        if enabled && !self.allow_encryption {
            return Err(HttpError::message(
                "Private chats require encryption support",
            ));
        }
        Ok(enabled)
    }

    pub async fn save(&self, mode: &str) -> Result<Self, HttpError> {
        self.requires_private(mode)?;
        let body = serde_json::json!({"mode":mode,"revision":self.revision});
        api_client(&build_url(ROOM_POLICY, &[])?, "PUT", Some(body.to_string())).await
    }
}

pub async fn room_policy() -> Result<RoomPolicy, HttpError> {
    api_client(&build_url(ROOM_POLICY, &[])?, "GET", None).await
}

#[test]
fn legacy_private_default_requires_encryption_when_restored() {
    let mut policy = RoomPolicy {
        mode: "standard".into(),
        private_room_creation: false,
        configured_private_room_creation: true,
        allow_encryption: false,
        revision: 3,
    };
    assert!(policy.requires_private("inherit").is_err());
    assert!(policy.requires_private("private").is_err());
    assert!(policy.requires_private("unknown").is_err());
    assert!(!policy.requires_private("standard").unwrap());
    policy.allow_encryption = true;
    assert!(policy.requires_private("inherit").unwrap());
}

pub async fn get_admin_snapshot() -> Result<Option<AdminSnapshot>, HttpError> {
    let path = build_url("/_palpo/admin/v1/readiness", &[])?;
    match api_client(&path, "GET", None).await {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.status == 404 => Ok(None),
        Err(e) => Err(e),
    }
}

#[test]
fn readiness_reports_degraded_state_and_requires_real_data() {
    let mut data = serde_json::json!({
        "readiness": {"ready":false, "startup_complete":true,"shutting_down":false,
            "database":"timed_out", "supervised_workers_healthy":true,
            "outbound_worker":{"ready":true,"restart_count":2}},
        "federation_enabled":false, "private_room_creation":true,
    });
    let snapshot: AdminSnapshot = serde_json::from_value(data.clone()).unwrap();
    assert!(snapshot.summary().contains("Not ready"));
    assert!(snapshot.summary().contains("Database: timed_out"));
    assert!(snapshot.summary().contains("Federation enabled: false"));
    data["readiness"]["shutting_down"] = true.into();
    let snapshot: AdminSnapshot = serde_json::from_value(data).unwrap();
    assert!(snapshot.summary().contains("Shutting down"));
    assert!(serde_json::from_str::<AdminSnapshot>("{}").is_err());
}

#[test]
fn readiness_accepts_unknown_room_creation_policy() {
    let degraded = serde_json::json!({
        "readiness": {"ready":false, "startup_complete":true, "shutting_down":false,
            "database":"timed_out", "supervised_workers_healthy":true,
            "outbound_worker":{"ready":true,"restart_count":2}},
        "federation_enabled":false,
        "private_room_creation":null,
    });
    let summary = serde_json::from_value::<AdminSnapshot>(degraded)
        .unwrap()
        .summary();
    assert!(summary.contains("Not ready"));
    assert!(summary.contains("Database: timed_out"));
    assert!(summary.contains("Private room creation policy: unknown"));
}

pub async fn get_server_version() -> Result<String, HttpError> {
    let url = build_url("/_palpo/admin/v1/server_version", &[])?;
    let response: ServerVersionResponse = api_client(&url, "GET", None).await?;
    Ok(response.server_version)
}

pub async fn get_supported_features() -> Result<SupportedFeatures, HttpError> {
    let base_url = get_base_url()?;
    let url = format!("{base_url}/_matrix/client/versions");

    use gloo_net::http::Request;
    let response = Request::get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| HttpError::message(e.to_string()))?;

    response
        .json()
        .await
        .map_err(|e| HttpError::message(e.to_string()))
}

pub async fn get_server_version_unauthenticated(base_url: &str) -> Result<String, HttpError> {
    let url = format!("{base_url}/_palpo/admin/v1/server_version");

    use gloo_net::http::Request;
    let response = Request::get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| HttpError::message(e.to_string()))?;

    let resp: ServerVersionResponse = response
        .json()
        .await
        .map_err(|e| HttpError::message(e.to_string()))?;

    Ok(resp.server_version)
}
