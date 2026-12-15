use crate::api::client::*;
use crate::types::*;
use crate::utils::cache::{cached, invalidate_cached_prefix, remove_cached};
use crate::utils::error::HttpError;
use crate::utils::mxid::return_mxid;

const USER_LIST_CACHE_TTL_MS: f64 = 30_000.0;
const USER_LIST_CACHE_PREFIX: &str = "users:list:";
const DASHBOARD_USER_COUNT_CACHE_KEY: &str = "dashboard_user_count";
const DASHBOARD_ACTIVE_USER_COUNT_CACHE_KEY: &str = "dashboard_active_user_count";

/// Page size used when fetching every user for the CSV export. The export
/// loops over pages until the backend's reported `total` is exhausted rather
/// than relying on one oversized request.
pub const EXPORT_PAGE_SIZE: u64 = 500;

fn user_list_cache_key(
    page: u64,
    per_page: u64,
    order_by: &str,
    order: &str,
    search_term: &str,
) -> String {
    let encoded_search = urlencoding::encode(search_term);
    format!("{USER_LIST_CACHE_PREFIX}{page}:{per_page}:{order_by}:{order}:{encoded_search}")
}

fn invalidate_user_related_caches() {
    invalidate_cached_prefix(USER_LIST_CACHE_PREFIX);
    remove_cached(DASHBOARD_USER_COUNT_CACHE_KEY);
    remove_cached(DASHBOARD_ACTIVE_USER_COUNT_CACHE_KEY);
}

fn map_user(user: User) -> UserRecord {
    // Palpo returns creation_ts in milliseconds (Matrix spec).
    let creation_ts_ms = user.creation_ts;
    let id = return_mxid(&user.name);
    let avatar_src = user.avatar_url.clone();
    UserRecord {
        id,
        avatar_src,
        creation_ts_ms,
        user,
    }
}

pub async fn get_user_count() -> Result<u64, HttpError> {
    let url = build_url("/_palpo/admin/v2/users", &[("limit", "1")])?;
    let response: UsersListResponse = api_client(&url, "GET", None).await?;
    Ok(response.total)
}

pub async fn get_active_user_count() -> Result<u64, HttpError> {
    let url = build_url(
        "/_palpo/admin/v2/users",
        &[
            ("limit", "1"),
            ("guests", "false"),
            ("deactivated", "false"),
        ],
    )?;
    let response: UsersListResponse = api_client(&url, "GET", None).await?;
    Ok(response.total)
}

pub async fn get_users(
    page: u64,
    per_page: u64,
    order_by: &str,
    order: &str,
    search_term: &str,
) -> Result<ListResponse<UserRecord>, HttpError> {
    let from = page.saturating_sub(1).saturating_mul(per_page);
    get_users_from(from, per_page, order_by, order, search_term).await
}

async fn get_users_from(
    from: u64,
    per_page: u64,
    order_by: &str,
    order: &str,
    search_term: &str,
) -> Result<ListResponse<UserRecord>, HttpError> {
    let from_str = from.to_string();
    let limit_str = per_page.to_string();
    let dir = get_search_order(order);

    let mut params = vec![
        ("from", from_str.as_str()),
        ("limit", limit_str.as_str()),
        ("order_by", order_by),
        ("dir", dir),
    ];

    // `/v2/users` filters on `name` (the localpart); it has no `search_term`.
    if !search_term.is_empty() {
        params.push(("name", search_term));
    }

    let url = build_url("/_palpo/admin/v2/users", &params)?;
    let response: UsersListResponse = api_client(&url, "GET", None).await?;

    Ok(ListResponse {
        data: response.users.into_iter().map(map_user).collect(),
        total: response.total,
    })
}

/// The server may cap page size. Advance by rows received, not by the
/// requested limit. Never present a partial or duplicate export as complete.
pub async fn export_users(mut write: impl FnMut(&UserRecord)) -> Result<usize, HttpError> {
    let mut progress = ExportProgress::default();
    loop {
        let response = get_users_from(
            progress.ids.len() as u64,
            EXPORT_PAGE_SIZE,
            "name",
            "ASC",
            "",
        )
        .await?;
        let done = progress.accept(
            response.total,
            response.data.iter().map(|row| row.id.as_str()),
        )?;
        for row in &response.data {
            write(row);
        }
        if done {
            return Ok(progress.ids.len());
        }
    }
}

#[derive(Default)]
struct ExportProgress {
    ids: std::collections::HashSet<String>,
    total: Option<u64>,
}

impl ExportProgress {
    fn accept<'a>(
        &mut self,
        total: u64,
        mut ids: impl Iterator<Item = &'a str>,
    ) -> Result<bool, HttpError> {
        let old = self.ids.len();
        if *self.total.get_or_insert(total) != total
            || !ids.all(|id| self.ids.insert(id.to_owned()))
        {
            return Err(HttpError::message(
                "The user list changed during export. Please retry.",
            ));
        }
        let count = self.ids.len() as u64;
        if count == total {
            Ok(true)
        } else if count > total || old == self.ids.len() {
            Err(HttpError::message(
                "The server returned an incomplete user list. Export cancelled.",
            ))
        } else {
            Ok(false)
        }
    }
}

pub async fn get_users_cached(
    page: u64,
    per_page: u64,
    order_by: &str,
    order: &str,
    search_term: &str,
) -> Result<ListResponse<UserRecord>, HttpError> {
    let cache_key = user_list_cache_key(page, per_page, order_by, order, search_term);
    cached(
        &cache_key,
        USER_LIST_CACHE_TTL_MS,
        get_users(page, per_page, order_by, order, search_term),
    )
    .await
}

pub async fn get_user(id: &str) -> Result<UserRecord, HttpError> {
    let encoded = urlencoding::encode(id);
    let url = build_url(&format!("/_palpo/admin/v2/users/{encoded}"), &[])?;
    let user: User = api_client(&url, "GET", None).await?;
    Ok(map_user(user))
}

// A same-origin Pasion proxy is always configured in the browser. Its URL
// says nothing about who owns credentials for this homeserver.
pub async fn delegated_accounts() -> Result<bool, HttpError> {
    let url = build_url("/_palpo/admin/v1/registration-policy", &[])?;
    match api_client::<serde_json::Value>(&url, "GET", None).await {
        Ok(policy) => match policy["authority"].as_str() {
            Some("delegated") => Ok(true),
            Some("palpo") => Ok(false),
            _ => Err(HttpError::message("Unknown account authority")),
        },
        Err(e) if e.status == 404 => Ok(crate::utils::config::get_pasion_public_url()
            .is_some_and(|url| !url.trim().is_empty())
            || crate::utils::storage::get_item("oauth_device_id").is_some()),
        Err(e) => Err(e),
    }
}

fn member_name<'a>(id: &'a str, server: &str) -> Result<&'a str, HttpError> {
    let name = match id.strip_prefix('@') {
        Some(mxid) => match mxid.split_once(':') {
            Some((name, domain)) if !server.is_empty() && domain == server => name,
            None => mxid,
            _ => {
                return Err(HttpError::message(
                    "Only local Matrix accounts can be managed",
                ));
            }
        },
        None => id,
    };
    if name.is_empty() || name.contains(['@', ':']) || name.chars().any(char::is_whitespace) {
        return Err(HttpError::message("Invalid local username"));
    }
    Ok(name)
}

pub fn local_member(id: &str) -> Result<&str, HttpError> {
    member_name(
        id,
        &crate::utils::config::get_home_server().unwrap_or_default(),
    )
}

#[test]
fn account_operations_never_strip_a_foreign_domain() {
    for id in ["louise", "@louise", "@louise:example.org:443"] {
        assert_eq!(member_name(id, "example.org:443").unwrap(), "louise");
    }
    for id in [
        "",
        "@",
        "a b",
        "louise:remote",
        "@louise:remote",
        "@louise:example.org",
    ] {
        assert!(member_name(id, "example.org:443").is_err());
    }
}

/// Never retry a delegated write against Matrix. A failed second step leaves
/// an identifiable Pasion account whose setup can be resumed by an admin.
pub async fn create_member(
    id: &str,
    data: CreateUserRequest,
    delegated: bool,
) -> Result<String, HttpError> {
    use crate::api::pasion::*;
    if !delegated || data.user_type.is_some() {
        return Ok(create_user(id, data).await?.id);
    }
    let name = local_member(id)?;
    if data.threepids.iter().any(|entry| entry.medium != "email") {
        return Err(HttpError::message(
            "Create the sign-in account without a phone number",
        ));
    }
    let home = crate::utils::config::get_home_server()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| HttpError::message("Missing homeserver name"))?;
    let account = pasion_create_user(name).await?;
    invalidate_user_related_caches();
    let incomplete = |e: HttpError| {
        HttpError::message(format!(
            "Account {name} created. Finish setup under Users → Sign-in accounts. {e}"
        ))
    };
    let mut patch = serde_json::json!({});
    if let Some(display) = data.displayname.filter(|v| !v.is_empty()) {
        patch["display_name"] = display.into();
    }
    if data.locked == Some(true) {
        patch["locked"] = true.into();
    }
    if data.deactivated == Some(true) {
        patch["deactivated"] = true.into();
    }
    if patch != serde_json::json!({}) {
        pasion_update_user(&account.id, patch)
            .await
            .map_err(incomplete)?;
    }
    for entry in data.threepids {
        pasion_add_user_email(&account.id, &entry.address)
            .await
            .map_err(incomplete)?;
    }
    if let Some(password) = data.password {
        pasion_set_password(&account.id, &password, false)
            .await
            .map_err(incomplete)?;
    }
    Ok(format!("@{name}:{home}"))
}

pub async fn create_user(id: &str, data: CreateUserRequest) -> Result<UserRecord, HttpError> {
    let user_id = return_mxid(id);
    let encoded = urlencoding::encode(&user_id);
    let url = build_url(&format!("/_palpo/admin/v2/users/{encoded}"), &[])?;
    let body = serde_json::to_string(&data).map_err(|e| HttpError::message(e.to_string()))?;
    let user: User = api_client(&url, "PUT", Some(body)).await?;
    invalidate_user_related_caches();
    Ok(map_user(user))
}

pub async fn update_user(id: &str, data: serde_json::Value) -> Result<UserRecord, HttpError> {
    let encoded = urlencoding::encode(id);
    let url = build_url(&format!("/_palpo/admin/v2/users/{encoded}"), &[])?;
    let body = serde_json::to_string(&data).map_err(|e| HttpError::message(e.to_string()))?;
    let user: User = api_client(&url, "PUT", Some(body)).await?;
    invalidate_user_related_caches();
    Ok(map_user(user))
}

pub async fn deactivate_user(id: &str, erase: bool) -> Result<(), HttpError> {
    let mxid = return_mxid(id);
    let encoded = urlencoding::encode(&mxid);
    let url = build_url(&format!("/_palpo/admin/v1/deactivate/{encoded}"), &[])?;
    let body = serde_json::json!({ "erase": erase }).to_string();
    let _: serde_json::Value = api_client(&url, "POST", Some(body)).await?;
    invalidate_user_related_caches();
    Ok(())
}

pub async fn set_user_deactivated(id: &str, deactivated: bool) -> Result<UserRecord, HttpError> {
    let mxid = return_mxid(id);
    let encoded = urlencoding::encode(&mxid);
    let url = build_url(&format!("/_palpo/admin/v2/users/{encoded}"), &[])?;
    let body = serde_json::json!({ "deactivated": deactivated }).to_string();
    let user: User = api_client(&url, "PUT", Some(body)).await?;
    invalidate_user_related_caches();
    Ok(map_user(user))
}

/// Which service carried out a deactivation or reactivation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AccountOwner {
    /// Pasion owns the account: the change is made there and Pasion applies
    /// it to the homeserver (deactivation runs as a background job).
    Pasion,
    /// The account only exists on the homeserver (bots, appservice users, or
    /// deployments without Pasion) and was changed there directly.
    Homeserver,
}

/// The Pasion account behind a Matrix user, if Pasion is configured and has
/// one with the same username. Only a 404 means "no account"; any other error
/// is returned so a failed lookup never silently bypasses Pasion.
pub async fn pasion_account_for(user_id: &str) -> Result<Option<PasionUser>, HttpError> {
    if crate::utils::storage::get_item("pasion_url").is_none() {
        return Ok(None);
    }
    let localpart = local_member(user_id)?;
    match crate::api::pasion::pasion_get_user_by_username(localpart).await {
        Ok(account) => Ok(Some(account)),
        Err(e) if e.status == 404 => Ok(None),
        Err(e) => Err(e),
    }
}

/// Deactivate a local Matrix account through the service that owns it.
///
/// Deactivating only the homeserver side of a Pasion account leaves Pasion
/// signing the user in to a Matrix account that rejects every request, so
/// Pasion accounts are deactivated in Pasion. Accounts without one, and a
/// Pasion account that is already deactivated there, are fully deactivated on
/// the homeserver (sessions, devices and room memberships).
pub async fn deactivate_account(id: &str, erase: bool) -> Result<AccountOwner, HttpError> {
    if let Some(account) = pasion_account_for(id).await?
        && account.deactivated_at.is_none()
    {
        crate::api::pasion::pasion_update_user(
            &account.id,
            serde_json::json!({ "deactivated": true, "hs_erase": erase }),
        )
        .await?;
        invalidate_user_related_caches();
        return Ok(AccountOwner::Pasion);
    }
    deactivate_user(id, erase).await?;
    Ok(AccountOwner::Homeserver)
}

/// Reactivate a local Matrix account through the service that owns it.
/// Pasion reactivates the homeserver account itself; an account Pasion still
/// considers active (for example one deactivated on the homeserver only) is
/// reactivated on the homeserver directly.
pub async fn reactivate_account(id: &str) -> Result<AccountOwner, HttpError> {
    if let Some(account) = pasion_account_for(id).await?
        && account.deactivated_at.is_some()
    {
        crate::api::pasion::pasion_update_user(
            &account.id,
            serde_json::json!({ "deactivated": false }),
        )
        .await?;
        invalidate_user_related_caches();
        return Ok(AccountOwner::Pasion);
    }
    set_user_deactivated(id, false).await?;
    Ok(AccountOwner::Homeserver)
}

pub async fn get_user_devices(
    user_id: &str,
    page: u64,
    per_page: u64,
) -> Result<ListResponse<DeviceRecord>, HttpError> {
    let from = (page - 1) * per_page;
    let encoded = urlencoding::encode(user_id);
    let from_str = from.to_string();
    let limit_str = per_page.to_string();
    let url = build_url(
        &format!("/_palpo/admin/v2/users/{encoded}/devices"),
        &[("from", &from_str), ("limit", &limit_str)],
    )?;

    #[derive(serde::Deserialize, serde::Serialize)]
    struct Resp {
        devices: Vec<Device>,
        total: u64,
    }

    let response: Resp = api_client(&url, "GET", None).await?;

    Ok(ListResponse {
        data: response
            .devices
            .into_iter()
            .map(|d| {
                let id = d.device_id.clone();
                DeviceRecord { id, device: d }
            })
            .collect(),
        total: response.total,
    })
}

pub async fn delete_user_device(user_id: &str, device_id: &str) -> Result<(), HttpError> {
    let encoded_user = urlencoding::encode(user_id);
    let encoded_device = urlencoding::encode(device_id);
    let url = build_url(
        &format!("/_palpo/admin/v2/users/{encoded_user}/devices/{encoded_device}"),
        &[],
    )?;
    let _: serde_json::Value = api_client(&url, "DELETE", None).await?;
    Ok(())
}

/// Always drain the first page because deletions shift the remaining rows.
pub async fn delete_all_user_devices(user_id: &str) -> Result<u64, HttpError> {
    let mut deleted = std::collections::HashSet::new();
    loop {
        let page = get_user_devices(user_id, 1, 100)
            .await
            .map_err(|e| deletion_error(deleted.len(), e))?;
        if page.data.is_empty() {
            if page.total == 0 {
                return Ok(deleted.len() as u64);
            }
            return Err(deletion_error(
                deleted.len(),
                HttpError::message("Empty page with devices remaining"),
            ));
        }
        for device in page.data {
            if deleted.contains(&device.id) {
                return Err(deletion_error(
                    deleted.len(),
                    HttpError::message("A deleted device appeared again"),
                ));
            }
            delete_user_device(user_id, &device.id)
                .await
                .map_err(|e| deletion_error(deleted.len(), e))?;
            deleted.insert(device.id);
        }
    }
}

fn deletion_error(deleted: usize, mut error: HttpError) -> HttpError {
    error.message = format!(
        "Deleted {deleted} devices before stopping. Refresh before retrying. {}",
        error.message
    );
    error
}

pub async fn delete_user_threepid(
    user_id: &str,
    medium: &str,
    address: &str,
) -> Result<(), HttpError> {
    // Fetch current user, filter out the target 3PID, PUT back
    let user = get_user(user_id).await?;
    let remaining: Vec<serde_json::Value> = user
        .user
        .threepids
        .iter()
        .filter(|tp| !(tp.medium == medium && tp.address == address))
        .map(|tp| serde_json::json!({ "medium": tp.medium, "address": tp.address }))
        .collect();
    let data = serde_json::json!({ "threepids": remaining });
    update_user(user_id, data).await?;
    Ok(())
}

pub async fn get_user_joined_rooms(
    user_id: &str,
    page: u64,
    per_page: u64,
) -> Result<ListResponse<String>, HttpError> {
    let from = (page - 1) * per_page;
    let encoded = urlencoding::encode(user_id);
    let from_str = from.to_string();
    let limit_str = per_page.to_string();
    let url = build_url(
        &format!("/_palpo/admin/v1/users/{encoded}/joined_rooms"),
        &[("from", &from_str), ("limit", &limit_str)],
    )?;

    #[derive(serde::Deserialize, serde::Serialize)]
    struct Resp {
        joined_rooms: Vec<String>,
        total: u64,
    }

    let response: Resp = api_client(&url, "GET", None).await?;

    Ok(ListResponse {
        data: response.joined_rooms,
        total: response.total,
    })
}

pub async fn check_username_available(username: &str) -> Result<bool, HttpError> {
    let user_id = return_mxid(username);
    let encoded = urlencoding::encode(&user_id);
    let url = build_url(&format!("/_palpo/admin/v2/users/{encoded}"), &[])?;
    match api_client::<User>(&url, "GET", None).await {
        Ok(_) => Ok(false),                    // user exists => not available
        Err(e) if e.status == 404 => Ok(true), // not found => available
        Err(e) => Err(e),
    }
}

pub async fn reset_password(id: &str, new_password: &str) -> Result<(), HttpError> {
    if delegated_accounts().await? {
        let account = pasion_account_for(id).await?.ok_or_else(|| {
            HttpError::message("Link the Matrix user to Pasion before resetting the password")
        })?;
        crate::api::pasion::pasion_reset_password(&account.id, new_password, false, true).await?;
        return Ok(());
    }
    let encoded = urlencoding::encode(id);
    let url = build_url(&format!("/_palpo/admin/v1/reset_password/{encoded}"), &[])?;
    let body = serde_json::json!({
        "new_password": new_password,
        "logout_devices": true,
    })
    .to_string();
    let _: serde_json::Value = api_client(&url, "POST", Some(body)).await?;
    Ok(())
}

pub async fn whois_user(user_id: &str) -> Result<crate::types::Whois, HttpError> {
    let encoded = urlencoding::encode(user_id);
    let url = build_url(&format!("/_palpo/admin/v1/whois/{encoded}"), &[])?;
    let whois: crate::types::Whois = api_client(&url, "GET", None).await?;
    Ok(whois)
}

pub async fn send_server_notice(user_id: &str, body: &str) -> Result<String, HttpError> {
    let mxid = return_mxid(user_id);
    let url = build_url("/_palpo/admin/v1/send_server_notice", &[])?;
    let req_body = serde_json::json!({
        "user_id": mxid,
        "content": {
            "msgtype": "m.text",
            "body": body,
        }
    })
    .to_string();

    #[derive(serde::Deserialize, serde::Serialize)]
    struct Resp {
        event_id: String,
    }

    let response: Resp = api_client(&url, "POST", Some(req_body)).await?;
    Ok(response.event_id)
}

#[cfg(test)]
mod bulk_tests {
    use super::*;

    #[test]
    fn export_advances_by_actual_rows_even_on_short_pages() {
        let mut p = ExportProgress::default();
        assert!(!p.accept(3, ["a", "b"].into_iter()).unwrap());
        assert_eq!(p.ids.len(), 2);
        assert!(p.accept(3, ["c"].into_iter()).unwrap());
        assert!(
            ExportProgress::default()
                .accept(0, std::iter::empty())
                .unwrap()
        );
    }

    #[test]
    fn export_rejects_changed_totals_repeats_and_empty_intermediate_pages() {
        for (total, ids) in [(3, vec!["b"]), (2, vec!["a"]), (2, vec![])] {
            let mut p = ExportProgress::default();
            assert!(!p.accept(2, ["a"].into_iter()).unwrap());
            assert!(p.accept(total, ids.into_iter()).is_err());
        }
    }

    #[test]
    fn partial_deletion_keeps_server_error_and_progress() {
        let e = deletion_error(3, HttpError::from_status(409, "Busy"));
        assert_eq!(e.status, 409);
        assert!(e.message.contains("3 devices"));
        assert!(e.message.contains("Busy"));
    }
}
