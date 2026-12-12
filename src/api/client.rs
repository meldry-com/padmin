use gloo_net::http::{Request, RequestBuilder};
use serde::de::DeserializeOwned;

use crate::utils::error::{HttpError, MatrixError, display_error};
use crate::utils::perf;
use crate::utils::storage;

/// Generate a short 8-character hex request ID from the current timestamp and a random value.
pub fn generate_request_id() -> String {
    let now = js_sys::Date::now() as u64;
    let rand = (js_sys::Math::random() * 0xFFFF as f64) as u64;
    let combined = now.wrapping_mul(31).wrapping_add(rand);
    format!("{:08x}", combined & 0xFFFF_FFFF)
}

/// Shared raw fetch primitive used by every backend client.
///
/// Handles header construction, body serialization, 204/4xx responses,
/// latency tracking, and JSON parsing. The caller supplies `format_error`,
/// which is invoked on any `status >= 400` to produce a (message, body)
/// tuple matching that backend's error envelope (Matrix errcode vs. Pasion
/// JSON:API text). 401 retry is the caller's responsibility — layer it on
/// top of this primitive.
pub async fn raw_fetch<T, F>(
    url: &str,
    method: &str,
    body: Option<String>,
    format_error: F,
) -> Result<T, HttpError>
where
    T: DeserializeOwned,
    F: Fn(u16, &str) -> (String, Option<MatrixError>),
{
    let generation = crate::api::auth::session_generation();
    let start_time = js_sys::Date::now();

    let rid = Some(generate_request_id());
    let token = storage::get_item("access_token");

    let mut builder: RequestBuilder = match method {
        "POST" => Request::post(url),
        "PUT" => Request::put(url),
        "PATCH" => Request::patch(url),
        "DELETE" => Request::delete(url),
        _ => Request::get(url),
    }
    .header("Accept", "application/json");

    if let Some(ref token) = token {
        builder = builder.header("Authorization", &format!("Bearer {token}"));
    }

    if body.is_some() {
        builder = builder.header("Content-Type", "application/json");
    }

    // Keep the timer alive until the response body has also been consumed.
    let controller = web_sys::AbortController::new()
        .map_err(|_| HttpError::message("Unable to create request controller"))?;
    let signal = controller.signal();
    let builder = builder.abort_signal(Some(&signal));
    let timeout_ms = if method == "GET" { 15_000 } else { 60_000 };
    let _timer = gloo_timers::callback::Timeout::new(timeout_ms, move || controller.abort());
    let transport_error = |error: gloo_net::Error| HttpError {
        message: if signal.aborted() {
            if method == "GET" {
                "Request timed out".into()
            } else {
                "Request timed out. Refresh to check the result before trying again.".into()
            }
        } else {
            error.to_string()
        },
        status: 0,
        body: None,
        request_id: rid.clone(),
    };
    let request = if let Some(body) = body {
        builder.body(body).map_err(|e| HttpError {
            message: e.to_string(),
            status: 0,
            body: None,
            request_id: rid.clone(),
        })?
    } else {
        builder.build().map_err(|e| HttpError {
            message: e.to_string(),
            status: 0,
            body: None,
            request_id: rid.clone(),
        })?
    };

    let response = request.send().await;
    ensure_current(generation, crate::api::auth::session_generation())?;
    let response = response.map_err(&transport_error)?;
    let status = response.status();
    let duration_ms = js_sys::Date::now() - start_time;
    perf::record_api_call(url, method, duration_ms, status);

    if status == 204 {
        // Return default for 204 No Content
        let empty = serde_json::from_str::<T>("{}").or_else(|_| serde_json::from_str::<T>("null"));
        return empty.map_err(|e| HttpError {
            message: e.to_string(),
            status,
            body: None,
            request_id: rid.clone(),
        });
    }

    let text = response.text().await;
    ensure_current(generation, crate::api::auth::session_generation())?;
    let text = text.map_err(transport_error)?;

    if status >= 400 {
        let (message, error_body) = format_error(status, &text);
        return Err(HttpError {
            message,
            status,
            body: error_body,
            request_id: rid,
        });
    }

    serde_json::from_str(&text).map_err(|e| HttpError {
        message: format!("JSON parse error: {e}"),
        status,
        body: None,
        request_id: rid,
    })
}

/// Format a Matrix-style error body (`{"errcode": "...", "error": "..."}`).
pub fn format_matrix_error(status: u16, text: &str) -> (String, Option<MatrixError>) {
    let error_body: Option<MatrixError> = serde_json::from_str(text).ok();
    let message = if let Some(ref eb) = error_body {
        display_error(&eb.errcode, status, eb.error.as_deref().unwrap_or(""))
    } else {
        display_error("M_INVALID", status, text)
    };
    (message, error_body)
}

pub async fn api_client<T: DeserializeOwned>(
    url: &str,
    method: &str,
    body: Option<String>,
) -> Result<T, HttpError> {
    authenticated_fetch(url, method, body, format_matrix_error).await
}

fn ensure_current(start: u64, current: u64) -> Result<(), HttpError> {
    if start == current {
        Ok(())
    } else {
        Err(HttpError::message("Response belongs to a retired session"))
    }
}

type ErrorFormatter = fn(u16, &str) -> (String, Option<MatrixError>);

/// Matrix and Pasion share one refresh policy. A refreshed token may be used
/// once, but neither a late response nor a refresh authorizes crossing login
/// generations, even when the next account already has a valid token.
pub(super) async fn authenticated_fetch<T: DeserializeOwned>(
    url: &str,
    method: &str,
    body: Option<String>,
    format_error: ErrorFormatter,
) -> Result<T, HttpError> {
    use crate::api::auth::{handle_forbidden, handle_unauthorized, session_generation};
    let generation = session_generation();
    let attempted = storage::get_item("access_token");
    let result = raw_fetch(url, method, body.clone(), format_error).await;
    ensure_current(generation, session_generation())?;
    match result.as_ref().err().map(|e| e.status) {
        Some(401) => {
            let current = storage::get_item("access_token");
            if (current.is_some() && attempted != current) || handle_unauthorized().await {
                ensure_current(generation, session_generation())?;
                return raw_fetch(url, method, body, format_error).await;
            }
        }
        Some(403) => handle_forbidden(),
        _ => {}
    }
    result
}

pub fn get_base_url() -> Result<String, HttpError> {
    // All API calls go through the Nginx reverse proxy (same origin).
    // Return empty string so paths like "/_palpo/admin/..." are relative.
    Ok(String::new())
}

pub fn get_home_server() -> Result<String, HttpError> {
    storage::get_item("home_server")
        .ok_or_else(|| HttpError::message("Home server not set. Please log in first."))
}

pub fn build_url(path: &str, params: &[(&str, &str)]) -> Result<String, HttpError> {
    let mut url = path.to_string();

    let query_params: Vec<String> = params
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
        .collect();

    if !query_params.is_empty() {
        url.push('?');
        url.push_str(&query_params.join("&"));
    }

    Ok(url)
}

pub fn get_search_order(order: &str) -> &'static str {
    match order.to_lowercase().as_str() {
        "desc" => "b",
        _ => "f",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_response_cannot_trigger_http_error_handling() {
        assert!(ensure_current(7, 7).is_ok());
        let retired = ensure_current(7, 8).unwrap_err();
        assert_eq!(retired.status, 0);
    }
}
