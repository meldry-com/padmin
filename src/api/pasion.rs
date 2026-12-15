use serde::de::DeserializeOwned;

use crate::api::client::authenticated_fetch;
use crate::types::*;
use crate::utils::error::{HttpError, MatrixError};
use crate::utils::storage;

fn get_pasion_url() -> Option<String> {
    storage::get_item("pasion_url")
}

/// Format a Pasion JSON:API error body. Pasion returns
/// `{"errors":[{"title":"..."}]}` rather than a Matrix errcode, so we
/// surface the raw text and key off the HTTP status. 503 is treated
/// specially as "server in maintenance mode".
fn format_pasion_error(status: u16, text: &str) -> (String, Option<MatrixError>) {
    if status == 503 {
        return ("Server is in maintenance mode".to_string(), None);
    }
    let title = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|body| {
            body.pointer("/errors/0/title")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        });
    match title {
        Some(title) => (format!("{title} ({})", status), None),
        None => (format!("Pasion error ({}): {text}", status), None),
    }
}

async fn pasion_fetch<T: DeserializeOwned>(
    path: &str,
    method: &str,
    body: Option<String>,
) -> Result<T, HttpError> {
    let base =
        get_pasion_url().ok_or_else(|| HttpError::message("Pasion URL is not configured"))?;
    let url = format!("{}/api/admin/v1{path}", base.trim_end_matches('/'));

    authenticated_fetch(&url, method, body, format_pasion_error).await
}

// ── JSON:API envelope helpers ──────────────────────────────────────────────
//
// Pasion's admin API wraps resources in a JSON:API envelope:
//
//   List:   {"meta":{"count":N},"data":[{"type":"...","id":"...","attributes":{...},"links":{...}}, ...]}
//   Single: {"data":{"type":"...","id":"...","attributes":{...},"links":{...}}}
//
// Frontend types (see `src/types/pasion.rs`) are flat structs, so these
// helpers hoist `id` into `attributes` before deserializing into `T`.
// Use `pasion_fetch` directly for endpoints that don't follow this
// envelope shape (e.g. `/connector-health` returns a plain object).

fn flatten_resource<T: DeserializeOwned>(item: &serde_json::Value) -> Result<T, HttpError> {
    let id = item.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let mut attrs = item.get("attributes").unwrap_or(item).clone();
    if let Some(obj) = attrs.as_object_mut() {
        if !id.is_null() {
            obj.insert("id".to_string(), id);
        }
    } else {
        return Err(HttpError::message("Pasion resource must be an object"));
    }
    serde_json::from_value(attrs).map_err(|e| HttpError::message(format!("JSON parse error: {e}")))
}

async fn pasion_fetch_list<T: DeserializeOwned>(
    path: &str,
) -> Result<PasionListResponse<T>, HttpError> {
    let raw: serde_json::Value = pasion_fetch(path, "GET", None).await?;
    let meta: PasionPaginationMeta = raw
        .get("meta")
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .unwrap_or_default();
    let data_arr = raw
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| HttpError::message("Pasion response is missing its data array"))?;
    let mut data = Vec::with_capacity(data_arr.len());
    for item in data_arr {
        data.push(flatten_resource::<T>(item)?);
    }
    Ok(PasionListResponse { data, meta })
}

/// Like [`pasion_fetch_list`], but also returns the total count and the
/// cursor of the last item when Pasion reports a next page.
async fn pasion_fetch_page<T: DeserializeOwned>(path: &str) -> Result<PasionPage<T>, HttpError> {
    let raw: serde_json::Value = pasion_fetch(path, "GET", None).await?;
    decode_page(&raw)
}

fn decode_page<T: DeserializeOwned>(raw: &serde_json::Value) -> Result<PasionPage<T>, HttpError> {
    let count = raw
        .pointer("/meta/count")
        .and_then(serde_json::Value::as_u64);
    let data_arr = raw
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| HttpError::message("Pasion response is missing its data array"))?;
    let has_next = raw
        .pointer("/links/next")
        .is_some_and(|next| !next.is_null());
    let next_cursor = if has_next {
        Some(
            data_arr
                .last()
                .and_then(|item| item.pointer("/meta/page/cursor"))
                .and_then(serde_json::Value::as_str)
                .filter(|cursor| !cursor.is_empty())
                .ok_or_else(|| HttpError::message("Pasion returned a next page without a cursor"))?
                .to_owned(),
        )
    } else {
        None
    };
    let mut data = Vec::with_capacity(data_arr.len());
    for item in data_arr {
        data.push(flatten_resource::<T>(item)?);
    }
    Ok(PasionPage {
        data,
        count,
        next_cursor,
    })
}

async fn pasion_fetch_one<T: DeserializeOwned>(
    path: &str,
    method: &str,
    body: Option<String>,
) -> Result<T, HttpError> {
    let raw: serde_json::Value = pasion_fetch(path, method, body).await?;
    // Single-resource envelope has the resource under `data`; some
    // endpoints return the bare resource (no envelope), so fall back
    // to the raw value in that case.
    let item = raw.get("data").unwrap_or(&raw);
    flatten_resource::<T>(item)
}

// ── Users ──────────────────────────────────────────────────────────────────

/// Filters for `GET /users`. `None` means "don't filter on this".
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PasionUserFilter {
    pub search: Option<String>,
    /// `active`, `locked` (includes deactivated) or `deactivated`.
    pub status: Option<String>,
    pub admin: Option<bool>,
}

/// List users. Pasion paginates with cursors (`page[first]` /
/// `page[after]`), not page numbers.
pub async fn pasion_get_users(
    filter: &PasionUserFilter,
    after: Option<&str>,
    page_size: u64,
) -> Result<PasionPage<PasionUser>, HttpError> {
    let mut path = format!("/users?page[first]={page_size}");
    if let Some(after) = after {
        path.push_str(&format!("&page[after]={}", urlencoding::encode(after)));
    }
    if let Some(search) = filter.search.as_deref().filter(|s| !s.is_empty()) {
        path.push_str(&format!("&filter[search]={}", urlencoding::encode(search)));
    }
    if let Some(status) = filter.status.as_deref().filter(|s| !s.is_empty()) {
        path.push_str(&format!("&filter[status]={}", urlencoding::encode(status)));
    }
    if let Some(admin) = filter.admin {
        path.push_str(&format!("&filter[admin]={admin}"));
    }
    pasion_fetch_page(&path).await
}

pub async fn pasion_get_user(id: &str) -> Result<PasionUser, HttpError> {
    pasion_fetch_one(&format!("/users/{}", urlencoding::encode(id)), "GET", None).await
}

pub async fn pasion_get_user_by_username(username: &str) -> Result<PasionUser, HttpError> {
    pasion_fetch_one(
        &format!("/users/by-username/{}", urlencoding::encode(username)),
        "GET",
        None,
    )
    .await
}

pub async fn pasion_create_user(username: &str) -> Result<PasionUser, HttpError> {
    let body = serde_json::json!({ "username": username });
    pasion_fetch_one("/users", "POST", Some(body.to_string())).await
}

fn link_request(username: &str) -> Result<(&'static str, String), HttpError> {
    let name = username.trim();
    if name.is_empty() || name.contains(['@', ':']) || name.chars().any(char::is_whitespace) {
        return Err(HttpError::message(
            "Enter only the local username, e.g. louise",
        ));
    }
    Ok((
        "/users/link-existing",
        serde_json::json!({"username": name}).to_string(),
    ))
}

pub async fn pasion_link_existing(username: &str) -> Result<PasionUser, HttpError> {
    let (path, body) = link_request(username)?;
    pasion_fetch_one(path, "POST", Some(body)).await
}

/// `PATCH /users/{id}`. Accepted keys: `display_name`, `avatar_url`,
/// `preferred_locale` (null clears), `admin`, `locked`, `deactivated`,
/// `hs_erase`.
pub async fn pasion_update_user(
    id: &str,
    data: serde_json::Value,
) -> Result<PasionUser, HttpError> {
    pasion_fetch_one(
        &format!("/users/{}", urlencoding::encode(id)),
        "PATCH",
        Some(data.to_string()),
    )
    .await
}

pub async fn pasion_set_password(
    id: &str,
    password: &str,
    skip_password_check: bool,
) -> Result<(), HttpError> {
    let body = serde_json::json!({
        "password": password,
        "skip_password_check": skip_password_check,
    });
    let _: serde_json::Value = pasion_fetch(
        &format!("/users/{}/set-password", urlencoding::encode(id)),
        "POST",
        Some(body.to_string()),
    )
    .await?;
    Ok(())
}

/// Existing-account reset is one server transaction. Do not fall back to
/// set-password on servers which lack the atomic reset operation.
pub async fn pasion_reset_password(
    id: &str,
    password: &str,
    skip_password_check: bool,
    end_browser_sessions: bool,
) -> Result<u64, HttpError> {
    #[derive(serde::Deserialize)]
    struct ResetResult {
        sessions_terminated: u64,
    }
    let body = serde_json::json!({ "password": password, "skip_password_check": skip_password_check, "end_browser_sessions": end_browser_sessions });
    let result: ResetResult = pasion_fetch(
        &format!("/users/{}/reset-password", urlencoding::encode(id)),
        "POST",
        Some(body.to_string()),
    )
    .await?;
    Ok(result.sessions_terminated)
}

/// Result of `POST /users/{id}/risk-action`.
#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct PasionRiskActionResult {
    #[serde(default)]
    pub sessions_terminated: Option<u64>,
}

pub async fn pasion_risk_action(
    id: &str,
    action: &str,
    reason: Option<&str>,
) -> Result<PasionRiskActionResult, HttpError> {
    // Pasion exposes a single POST /users/{id}/risk-action endpoint that
    // takes a lock or terminate_sessions action and an optional reason.
    let body = serde_json::json!({ "action": action, "reason": reason });
    pasion_fetch(
        &format!("/users/{}/risk-action", urlencoding::encode(id)),
        "POST",
        Some(body.to_string()),
    )
    .await
}

// ── User Emails ────────────────────────────────────────────────────────────

#[derive(Debug, Copy, Clone)]
pub enum AccountList {
    Emails,
    BrowserSessions,
    ClientSessions,
}

impl AccountList {
    fn path(self, user: &str, after: Option<&str>) -> String {
        let resource = match self {
            Self::Emails => "user-emails",
            Self::BrowserSessions => "user-sessions",
            Self::ClientSessions => "oauth2-sessions",
        };
        let mut path = format!(
            "/{resource}?page[first]=25&filter[user]={}",
            urlencoding::encode(user)
        );
        if !matches!(self, Self::Emails) {
            path.push_str("&filter[status]=active");
        }
        if let Some(cursor) = after {
            path.push_str("&page[after]=");
            path.push_str(&urlencoding::encode(cursor));
        }
        path
    }

    pub async fn fetch<T: DeserializeOwned>(
        self,
        user: &str,
        after: Option<&str>,
    ) -> Result<PasionPage<T>, HttpError> {
        pasion_fetch_page(&self.path(user, after)).await
    }
}

pub async fn pasion_add_user_email(
    user_id: &str,
    email: &str,
) -> Result<PasionUserEmail, HttpError> {
    let body = serde_json::json!({ "user_id": user_id, "email": email });
    pasion_fetch_one("/user-emails", "POST", Some(body.to_string())).await
}

pub async fn pasion_update_user_email(
    id: &str,
    data: serde_json::Value,
) -> Result<PasionUserEmail, HttpError> {
    pasion_fetch_one(
        &format!("/user-emails/{}", urlencoding::encode(id)),
        "PATCH",
        Some(data.to_string()),
    )
    .await
}

pub async fn pasion_delete_user_email(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/user-emails/{}", urlencoding::encode(id)),
        "DELETE",
        None,
    )
    .await?;
    Ok(())
}

// ── Browser Sessions ───────────────────────────────────────────────────────
// Pasion exposes these as /user-sessions on the admin side; we keep the
// "browser session" vocabulary in the frontend names because that's what
// users see in the UI.

pub async fn pasion_finish_browser_session(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/user-sessions/{}/finish", urlencoding::encode(id)),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

// ── OAuth2 Sessions ────────────────────────────────────────────────────────

pub async fn pasion_get_oauth2_sessions(
    user_id: Option<&str>,
) -> Result<Vec<PasionOAuth2Session>, HttpError> {
    let path = if let Some(uid) = user_id {
        format!("/oauth2-sessions?filter[user]={}", urlencoding::encode(uid))
    } else {
        "/oauth2-sessions".to_string()
    };
    Ok(pasion_fetch_list::<PasionOAuth2Session>(&path).await?.data)
}

pub async fn pasion_get_oauth2_session(id: &str) -> Result<PasionOAuth2Session, HttpError> {
    pasion_fetch_one(
        &format!("/oauth2-sessions/{}", urlencoding::encode(id)),
        "GET",
        None,
    )
    .await
}

pub async fn pasion_finish_oauth2_session(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/oauth2-sessions/{}/finish", urlencoding::encode(id)),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

// ── Personal Sessions (API Tokens) ─────────────────────────────────────────
// Pasion calls these "personal sessions" internally — what users see as a
// personal access token is implemented as a session with a long-lived
// access token attached.

pub async fn pasion_get_personal_sessions() -> Result<Vec<PasionPersonalSession>, HttpError> {
    Ok(
        pasion_fetch_list::<PasionPersonalSession>("/personal-sessions")
            .await?
            .data,
    )
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CreatePersonalSessionRequest {
    pub actor_user_id: String,
    pub human_name: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u32>,
}
pub async fn pasion_create_personal_session(
    data: CreatePersonalSessionRequest,
) -> Result<PasionPersonalSession, HttpError> {
    pasion_fetch_one(
        "/personal-sessions",
        "POST",
        Some(serde_json::to_string(&data).map_err(|e| HttpError::message(e.to_string()))?),
    )
    .await
}

pub async fn pasion_get_personal_session(id: &str) -> Result<PasionPersonalSession, HttpError> {
    pasion_fetch_one(
        &format!("/personal-sessions/{}", urlencoding::encode(id)),
        "GET",
        None,
    )
    .await
}

pub async fn pasion_regenerate_personal_session(
    id: &str,
) -> Result<PasionPersonalSession, HttpError> {
    pasion_fetch_one(
        &format!("/personal-sessions/{}/regenerate", urlencoding::encode(id)),
        "POST",
        None,
    )
    .await
}

pub async fn pasion_revoke_personal_session(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/personal-sessions/{}/revoke", urlencoding::encode(id)),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

// ── Registration Tokens ────────────────────────────────────────────────────
// Pasion exposes these as /user-registration-tokens on the admin side.

pub async fn pasion_get_registration_tokens() -> Result<Vec<PasionRegistrationToken>, HttpError> {
    Ok(
        pasion_fetch_list::<PasionRegistrationToken>("/user-registration-tokens")
            .await?
            .data,
    )
}

pub async fn pasion_create_registration_token(
    data: serde_json::Value,
) -> Result<PasionRegistrationToken, HttpError> {
    pasion_fetch_one("/user-registration-tokens", "POST", Some(data.to_string())).await
}

pub async fn pasion_update_registration_token(
    id: &str,
    data: serde_json::Value,
) -> Result<PasionRegistrationToken, HttpError> {
    pasion_fetch_one(
        &format!("/user-registration-tokens/{}", urlencoding::encode(id)),
        "PUT",
        Some(data.to_string()),
    )
    .await
}

pub async fn pasion_revoke_registration_token(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!(
            "/user-registration-tokens/{}/revoke",
            urlencoding::encode(id)
        ),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

pub async fn pasion_unrevoke_registration_token(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!(
            "/user-registration-tokens/{}/unrevoke",
            urlencoding::encode(id)
        ),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

// ── Upstream OAuth Providers ───────────────────────────────────────────────

pub async fn pasion_get_upstream_providers() -> Result<Vec<PasionUpstreamProvider>, HttpError> {
    Ok(
        pasion_fetch_list::<PasionUpstreamProvider>("/upstream-oauth-providers")
            .await?
            .data,
    )
}

pub async fn pasion_get_upstream_provider(id: &str) -> Result<PasionUpstreamProvider, HttpError> {
    pasion_fetch_one(
        &format!("/upstream-oauth-providers/{}", urlencoding::encode(id)),
        "GET",
        None,
    )
    .await
}

pub async fn pasion_create_upstream_provider(
    data: serde_json::Value,
) -> Result<PasionUpstreamProvider, HttpError> {
    pasion_fetch_one("/upstream-oauth-providers", "POST", Some(data.to_string())).await
}

pub async fn pasion_update_upstream_provider(
    id: &str,
    data: serde_json::Value,
) -> Result<PasionUpstreamProvider, HttpError> {
    pasion_fetch_one(
        &format!("/upstream-oauth-providers/{}", urlencoding::encode(id)),
        "PATCH",
        Some(data.to_string()),
    )
    .await
}

pub async fn pasion_delete_upstream_provider(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/upstream-oauth-providers/{}", urlencoding::encode(id)),
        "DELETE",
        None,
    )
    .await?;
    Ok(())
}

pub async fn pasion_disable_upstream_provider(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!(
            "/upstream-oauth-providers/{}/disable",
            urlencoding::encode(id)
        ),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

pub async fn pasion_enable_upstream_provider(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!(
            "/upstream-oauth-providers/{}/enable",
            urlencoding::encode(id)
        ),
        "POST",
        None,
    )
    .await?;
    Ok(())
}

// ── Upstream OAuth Links ───────────────────────────────────────────────────

pub async fn pasion_get_upstream_links(
    user_id: Option<&str>,
    provider_id: Option<&str>,
) -> Result<Vec<PasionUpstreamLink>, HttpError> {
    let mut params = Vec::new();
    if let Some(uid) = user_id {
        params.push(format!("filter[user]={}", urlencoding::encode(uid)));
    }
    if let Some(pid) = provider_id {
        params.push(format!("filter[provider]={}", urlencoding::encode(pid)));
    }
    let path = if params.is_empty() {
        "/upstream-oauth-links".to_string()
    } else {
        format!("/upstream-oauth-links?{}", params.join("&"))
    };
    Ok(pasion_fetch_list::<PasionUpstreamLink>(&path).await?.data)
}

pub async fn pasion_create_upstream_link(
    data: serde_json::Value,
) -> Result<PasionUpstreamLink, HttpError> {
    pasion_fetch_one("/upstream-oauth-links", "POST", Some(data.to_string())).await
}

pub async fn pasion_delete_upstream_link(id: &str) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        &format!("/upstream-oauth-links/{}", urlencoding::encode(id)),
        "DELETE",
        None,
    )
    .await?;
    Ok(())
}

// ── Audit Log ──────────────────────────────────────────────────────────────

pub async fn pasion_get_audit_feed(limit: u64) -> Result<PasionAuditFeedResponse, HttpError> {
    let path = format!("/audit-feed?limit={limit}");
    pasion_fetch(&path, "GET", None).await
}

// ── Notification Channels ──────────────────────────────────────────────────
// Pasion returns `{channels: [{channel, configured}]}` (not JSON:API).

pub async fn pasion_get_notification_channels() -> Result<Vec<PasionNotificationChannel>, HttpError>
{
    let raw: serde_json::Value = pasion_fetch("/notification-channels", "GET", None).await?;
    let channels = raw
        .get("channels")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    serde_json::from_value(channels)
        .map_err(|e| HttpError::message(format!("JSON parse error: {e}")))
}

// ── Notification Templates ─────────────────────────────────────────────────
// Pasion returns `{templates: [{key, description}]}` (not JSON:API).

pub async fn pasion_get_notification_templates()
-> Result<Vec<PasionNotificationTemplate>, HttpError> {
    let raw: serde_json::Value = pasion_fetch("/notification-templates", "GET", None).await?;
    let templates = raw
        .get("templates")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    serde_json::from_value(templates)
        .map_err(|e| HttpError::message(format!("JSON parse error: {e}")))
}

pub async fn pasion_publish_template(data: serde_json::Value) -> Result<(), HttpError> {
    let _: serde_json::Value = pasion_fetch(
        "/notification-templates/publish",
        "POST",
        Some(data.to_string()),
    )
    .await?;
    Ok(())
}

// ── Site Config ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct RegistrationPolicy {
    pub registration_mode: Option<String>,
    pub override_mode: Option<String>,
    pub revision: i64,
    pub password_login_enabled: bool,
    pub password_registration_enabled: bool,
    pub registration_token_required: bool,
}

impl RegistrationPolicy {
    pub fn selection(&self) -> &str {
        self.override_mode.as_deref().unwrap_or("inherit")
    }

    pub fn update_body(&self, mode: &str) -> Result<String, HttpError> {
        if !matches!(mode, "open" | "closed" | "invite_only" | "inherit") {
            return Err(HttpError::message("Unknown registration mode"));
        }
        if mode == "invite_only" && !self.password_login_enabled {
            return Err(HttpError::message("Invitations require password login"));
        }
        Ok(serde_json::json!({"registration_mode":mode,"revision":self.revision}).to_string())
    }
}

pub async fn registration_policy() -> Result<RegistrationPolicy, HttpError> {
    pasion_fetch("/registration-policy", "GET", None).await
}

pub async fn update_registration_policy(
    policy: &RegistrationPolicy,
    mode: &str,
) -> Result<RegistrationPolicy, HttpError> {
    let body = policy.update_body(mode)?;
    pasion_fetch("/registration-policy", "PATCH", Some(body)).await
}

#[test]
fn registration_updates_are_versioned_and_explicit() {
    let policy:RegistrationPolicy = serde_json::from_value(serde_json::json!({
        "registration_mode":null, "override_mode":null, "revision":7,
        "password_login_enabled":false, "password_registration_enabled":false, "registration_token_required":false
    })).unwrap();
    assert_eq!(policy.selection(), "inherit");
    assert!(policy.update_body("invite_only").is_err());
    assert!(policy.update_body("").is_err());
    for mode in ["open", "closed", "inherit"] {
        let body: serde_json::Value =
            serde_json::from_str(&policy.update_body(mode).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"registration_mode":mode,"revision":7})
        );
    }
}

pub async fn pasion_get_site_config() -> Result<serde_json::Value, HttpError> {
    pasion_fetch("/site-config", "GET", None).await
}

// ── Connector Health ───────────────────────────────────────────────────────

pub async fn pasion_get_connector_health() -> Result<Vec<PasionConnectorHealth>, HttpError> {
    // Endpoint lives at /api/admin/v1/connector-health and returns
    // `{providers: [{provider, homeserver, status, error?}]}` — not the
    // JSON:API envelope, so we fetch raw and pick the inner array.
    let raw: serde_json::Value = pasion_fetch("/connector-health", "GET", None).await?;
    let providers = raw
        .get("providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    serde_json::from_value(providers)
        .map_err(|e| HttpError::message(format!("JSON parse error: {e}")))
}

// ── Version ────────────────────────────────────────────────────────────────

pub async fn pasion_get_version() -> Result<PasionVersion, HttpError> {
    pasion_fetch("/version", "GET", None).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn linking_uses_a_dedicated_endpoint_and_only_a_localpart() {
        let (path, body) = super::link_request(" louise ").unwrap();
        assert_eq!(path, "/users/link-existing");
        assert_eq!(body, r#"{"username":"louise"}"#);
        for invalid in ["", " ", "@louise:example.org", "a b", "louise:remote"] {
            assert!(super::link_request(invalid).is_err());
        }
    }

    use super::*;

    #[test]
    fn personal_session_wire_matches_required_actor_and_one_time_access_token() {
        let request = CreatePersonalSessionRequest {
            actor_user_id: "actor-id".into(),
            human_name: "Automation".into(),
            scope: "openid".into(),
            expires_in: None,
        };
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"actor_user_id":"actor-id","human_name":"Automation","scope":"openid"})
        );
        let session: PasionPersonalSession = flatten_resource(&serde_json::json!({"id":"session-id","attributes":{"actor_user_id":"actor-id","human_name":"Automation","scope":"openid","access_token":"one-time"}})).unwrap();
        assert_eq!(session.user_id.as_deref(), Some("actor-id"));
        assert_eq!(session.name.as_deref(), Some("Automation"));
        assert_eq!(session.token.as_deref(), Some("one-time"));
        let list_row: PasionPersonalSession = flatten_resource(&serde_json::json!({"id":"session-id","attributes":{"actor_user_id":"actor-id","human_name":"Automation","scope":"openid"}})).unwrap();
        assert!(list_row.token.is_none());
    }

    #[test]
    fn flatten_preserves_resource_identity_and_bare_attributes() {
        let user: PasionUser = flatten_resource(&serde_json::json!({
            "id":"account/id", "attributes":{"id":"untrusted-attribute-id","username":"alice","admin":true}
        })).unwrap();
        assert_eq!(user.id, "account/id");
        assert_eq!(user.username, "alice");
        assert!(user.admin);
        let user: PasionUser =
            flatten_resource(&serde_json::json!({"id":"bob","username":"bob"})).unwrap();
        assert_eq!(user.username, "bob");
        assert!(flatten_resource::<PasionUser>(&serde_json::Value::Null).is_err());
        assert!(flatten_resource::<PasionUser>(&serde_json::json!({"attributes":[]})).is_err());
    }

    #[test]
    fn errors_preserve_backend_title_status_and_maintenance() {
        assert_eq!(
            format_pasion_error(409, r#"{"errors":[{"title":"Account exists"}]}"#).0,
            "Account exists (409)"
        );
        assert_eq!(
            format_pasion_error(503, "ignored").0,
            "Server is in maintenance mode"
        );
        assert!(
            format_pasion_error(502, "upstream failed")
                .0
                .contains("upstream failed")
        );
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn account_pages_preserve_user_status_and_cursor() {
        for list in [
            AccountList::Emails,
            AccountList::BrowserSessions,
            AccountList::ClientSessions,
        ] {
            let first = list.path("user", None);
            assert!(first.contains("filter[user]=user"));
            assert_eq!(
                first.contains("filter[status]=active"),
                !matches!(list, AccountList::Emails)
            );
            assert_eq!(
                list.path("user", Some("a/b")),
                format!("{first}&page[after]=a%2Fb")
            );
        }
    }

    #[test]
    fn last_resource_supplies_cursor_only_when_another_page_exists() {
        let mut raw = serde_json::json!({
            "data":[{"id":"row","attributes":{},"meta":{"page":{"cursor":"next-id"}}}],
            "links":{"next":"/page2"}, "meta":{"count":101}
        });
        let page = decode_page::<PasionUserEmail>(&raw).unwrap();
        assert_eq!(page.count, Some(101));
        assert_eq!(page.next_cursor.as_deref(), Some("next-id"));
        raw["data"][0]["meta"] = serde_json::Value::Null;
        assert!(decode_page::<PasionUserEmail>(&raw).is_err());
        raw["links"]["next"] = serde_json::Value::Null;
        assert!(
            decode_page::<PasionUserEmail>(&raw)
                .unwrap()
                .next_cursor
                .is_none()
        );
    }
}
