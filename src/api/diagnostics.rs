//! Authentication diagnostics. Every result retains the endpoint and HTTP status.
use crate::api::{auth, server_info};
use gloo_net::http::Request;

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub name: String,
    pub endpoint: String,
    pub outcome: String,
}
fn check(name: &str, endpoint: &str, outcome: impl Into<String>) -> Diagnostic {
    Diagnostic {
        name: name.into(),
        endpoint: endpoint.into(),
        outcome: outcome.into(),
    }
}
fn registration_summary(config: &serde_json::Value, delegated: bool) -> String {
    let mode = match config["registration_mode"].as_str() {
        Some("invite_only") => {
            "Invitation required. Go to Users → Sign-in accounts to issue a single-use link."
        }
        Some("closed") => "Closed to self-registration. Administrators can create accounts.",
        Some("open") => "Open subject to the enabled sign-up methods.",
        _ => "No global policy reported. Check individual sign-up methods.",
    };
    let fields: &[&str] = if delegated {
        &[
            "password_registration_enabled",
            "registration_token_required",
        ]
    } else {
        &[
            "local_registration_enabled",
            "guest_registration_enabled",
            "oidc_registration_enabled",
            "jwt_registration_enabled",
            "token_required",
        ]
    };
    let mut lines = vec![mode.to_string()];
    for key in fields {
        if let Some(flag) = config[key].as_bool() {
            lines.push(format!("{} = {flag}", key.replace('_', " ")));
        }
    }
    lines.push(
        if delegated {
            "Manage registration in Users → Sign-in accounts on supported Pasion servers."
        } else {
            "Manage registration in palpo.toml."
        }
        .into(),
    );
    lines.join("\n")
}

#[test]
fn registration_policy_handles_legacy_and_closed_servers() {
    use serde_json::json;
    let legacy = registration_summary(&json!({"password_registration_enabled":false}), true);
    assert!(legacy.contains("No global policy"));
    assert!(legacy.contains("password registration enabled = false"));
    let closed = registration_summary(
        &json!({"registration_mode":"closed","registration_token":"secret"}),
        false,
    );
    assert!(closed.contains("Closed to self-registration"));
    assert!(!closed.contains("secret"));
    assert!(closed.contains("palpo.toml"));
}

pub async fn discover() -> Vec<Diagnostic> {
    let mut out = Vec::new();
    out.push(check(
        "Server version",
        "/_palpo/admin/v1/server_version",
        match server_info::get_server_version_unauthenticated("").await {
            Ok(v) => v,
            Err(e) => e.to_string(),
        },
    ));
    out.push(check(
        "Login methods",
        "/_matrix/client/v3/login",
        match auth::get_login_flows("").await {
            Ok(v) => v
                .iter()
                .map(|v| v.flow_type.clone())
                .collect::<Vec<_>>()
                .join(", "),
            Err(e) => e.to_string(),
        },
    ));
    match auth::get_auth_issuer("").await {
        Ok(value) => {
            if let Some(issuer) = value.get("issuer").and_then(|v| v.as_str()) {
                out.push(check(
                    "Authentication issuer",
                    "/_matrix/client/unstable/org.matrix.msc2965/auth_issuer",
                    issuer,
                ));
                match auth::get_oidc_discovery(issuer).await {
                    Ok(doc) => {
                        for key in [
                            "authorization_endpoint",
                            "token_endpoint",
                            "registration_endpoint",
                            "device_authorization_endpoint",
                        ] {
                            out.push(check(
                                key,
                                issuer,
                                doc.get(key)
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Not advertised"),
                            ));
                        }
                        out.push(check(
                            "Supported scopes",
                            issuer,
                            doc.get("scopes_supported")
                                .map(ToString::to_string)
                                .unwrap_or_else(|| "Not advertised".into()),
                        ));
                    }
                    Err(e) => out.push(check("OIDC discovery", issuer, e.to_string())),
                }
            } else {
                out.push(check(
                    "Authentication issuer",
                    "/_matrix/client/unstable/org.matrix.msc2965/auth_issuer",
                    "No issuer advertised; OIDC discovery skipped",
                ));
            }
        }
        Err(e) => out.push(check(
            "Authentication issuer",
            "/_matrix/client/unstable/org.matrix.msc2965/auth_issuer",
            e.to_string(),
        )),
    }
    let path = "/_palpo/admin/v1/registration-policy";
    let policy = match super::client::build_url(path, &[]) {
        Ok(url) => super::client::api_client::<serde_json::Value>(&url, "GET", None).await,
        Err(error) => Err(error),
    };
    let authority = policy.as_ref().ok().and_then(|v| v["authority"].as_str());
    if authority == Some("palpo") {
        if let Ok(config) = &policy {
            out.push(check(
                "Palpo registration policy",
                path,
                registration_summary(config, false),
            ));
        }
        return out;
    }
    if let Err(error) = &policy {
        out.push(check(
            "Palpo registration policy",
            path,
            format!("Policy unavailable on this server. {error}"),
        ));
    }
    let site = check(
        "Pasion site configuration",
        "/api/admin/v1/site-config",
        match crate::api::pasion::pasion_get_site_config().await {
            Ok(value) => {
                let config = value
                    .get("data")
                    .and_then(|v| v.get("attributes"))
                    .unwrap_or(&value);
                out.push(check(
                    "Pasion registration policy",
                    "/api/admin/v1/site-config",
                    registration_summary(config, true),
                ));
                let fields = [
                    "issuer",
                    "server_name",
                    "registration_enabled",
                    "password_login_enabled",
                    "email_verification_required",
                ];
                let known = fields
                    .into_iter()
                    .filter_map(|key| config.get(key).map(|v| format!("{key}: {v}")))
                    .collect::<Vec<_>>();
                if known.is_empty() {
                    "Site configuration available; no recognized public diagnostic flags".into()
                } else {
                    known.join("; ")
                }
            }
            Err(error) => error.to_string(),
        },
    );
    out.push(site);
    out
}
pub async fn probe() -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for (name, path) in [
        ("Matrix login", "/_matrix/client/v3/login"),
        ("Well-known discovery", "/.well-known/matrix/client"),
        ("Consent endpoint", "/_matrix/consent"),
    ] {
        match Request::get(path)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(response) => {
                let status = response.status();
                let mut detail = format!("HTTP {status}");
                if path.contains("well-known") && status < 400 {
                    detail.push_str(&match response.json::<serde_json::Value>().await {
                        Ok(json) => format!(
                            "; homeserver: {}; delegated authentication: {}",
                            json.get("m.homeserver").is_some(),
                            json.get("org.matrix.msc2965.authentication")
                                .or_else(|| json.get("m.authentication"))
                                .map(ToString::to_string)
                                .unwrap_or_else(|| "not advertised".into())
                        ),
                        Err(e) => format!("; invalid JSON: {e}"),
                    });
                }
                out.push(check(name, path, detail));
            }
            Err(e) => out.push(check(name, path, format!("Unreachable: {e}"))),
        }
    }
    let path = "/_matrix/client/v3/register";
    match Request::post(path)
        .header("Content-Type", "application/json")
        .body("{}")
    {
        Ok(request) => match request.send().await {
            Ok(response) => {
                let status = response.status();
                let detail = match status {
                    401 => "Registration available; UIA required",
                    403 => "Registration disabled or requires a token",
                    500.. => "Server failure",
                    _ => "Registration endpoint responded",
                };
                out.push(check(
                    "Registration",
                    path,
                    format!("HTTP {status}; {detail}"),
                ));
            }
            Err(e) => out.push(check("Registration", path, format!("Unreachable: {e}"))),
        },
        Err(e) => out.push(check("Registration", path, e.to_string())),
    }
    out
}
