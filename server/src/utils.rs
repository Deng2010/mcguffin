use crate::error::{http_error, json_error, ErrorCode};
use crate::state::{AppState, ADMIN_USER_ID};
use crate::types::{self, AuditEntry, User};
use axum::extract::FromRef;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;

const SESSION_MAX_AGE_SECS: i64 = 24 * 60 * 60; // 24 hours

// ============== URL Encoding ==============

pub fn url_encode(s: &str) -> String {
    let mut result = String::new();
    for c in s.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => result.push(c),
            _ => {
                for b in c.to_string().as_bytes() {
                    result.push_str(&format!("%{:02X}", b));
                }
            }
        }
    }
    result
}

// ============== Auth Header Parser ==============

pub fn get_token_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.to_string())
}

// ============== Shared Auth Helpers ==============

/// Resolve user from token; returns (user_id, user)
/// Checks session expiry (24h inactivity) and updates last_active timestamp
/// 双写：HashMap + SQLite
pub async fn resolve_user(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> Option<(String, User)> {
    let token = get_token_from_headers(headers)?;
    let now = Utc::now();

    // Check session expiry — use read lock for common case (hot path)
    let user_id = {
        let sessions = state.sessions.read().await;
        let entry = sessions.get(&token)?;
        let elapsed = (now - entry.last_active).num_seconds();
        if elapsed > SESSION_MAX_AGE_SECS {
            // Session expired — clean up (write lock, rare case)
            drop(sessions);
            {
                let mut sessions_w = state.sessions.write().await;
                sessions_w.remove(&token);
            }
            state.remove_session(&token).await;
            return None;
        }
        entry.user_id.clone()
    };

    let users = state.users.read().await;
    let mut user = users.get(&user_id)?.clone();
    drop(users);
    user.effective_role = user.compute_effective_role().to_string();
    Some((user_id, user))
}

/// Check if user has admin role (includes superadmin)
pub async fn is_admin(state: &AppState, user_id: &str) -> bool {
    let users = state.users.read().await;
    users
        .get(user_id)
        .map(|u| u.role == "admin" || u.role == "superadmin")
        .unwrap_or(false)
}

/// Check if user is the superadmin
pub async fn is_superadmin(_state: &AppState, user_id: &str) -> bool {
    user_id == ADMIN_USER_ID
}

/// Check if user is a team member
pub async fn is_team_member(state: &AppState, user_id: &str) -> bool {
    let members = state.team_members.read().await;
    members.values().any(|m| m.user_id == user_id)
}

// ============== Unified Permission Check ==============

/// Resolve user from headers, check session validity, and verify the user has the
/// given permission. Returns the (user_id, User) pair on success.
///
/// On failure returns an appropriate HTTP error response (401 Unauthorized or
/// 403 Forbidden) that can be `?`-returned from the handler.
pub async fn require_permission(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    permission: &str,
) -> Result<(String, User), impl IntoResponse> {
    let (user_id, user) = resolve_user(state, headers).await.ok_or_else(|| {
        http_error(
            ErrorCode::AUTH_UNAUTHORIZED,
            ErrorCode::AUTH_UNAUTHORIZED.default_message(),
        )
    })?;

    if !check_permission(state, &user, permission).await {
        state
            .log_audit(AuditEntry {
                timestamp: Utc::now(),
                user_id: user_id.clone(),
                user_name: user.display_name.clone(),
                action: permission.to_string(),
                resource: String::new(),
                result: "deny".to_string(),
                reason: "权限检查未通过".to_string(),
            })
            .await;
        return Err((
            ErrorCode::PERMISSION_DENIED.status(),
            Json(serde_json::json!({
                "success": false,
                "code": ErrorCode::PERMISSION_DENIED.code(),
                "message": format!("没有「{}」权限", permission),
                "hint": ErrorCode::PERMISSION_DENIED.hint(),
            })),
        ));
    }

    Ok((user_id, user))
}

/// Check whether a user has a given permission.
/// It is a membership test over [`effective_permissions`], so the role,
/// individual and group grants always agree with the permission list exposed
/// to the frontend. The superadmin always holds the wildcard.
pub async fn check_permission(state: &AppState, user: &User, permission: &str) -> bool {
    // The superadmin is defined as having all permissions. This must never
    // depend on the configurable role→permission map: saving the admin
    // permissions page with a payload that omits `superadmin` (or a config
    // file edited by hand) must not lock the superadmin out of the admin
    // panel or hide problems from them.
    if user.role == "superadmin" || user.id == ADMIN_USER_ID {
        return true;
    }
    effective_permissions(state, user)
        .await
        .iter()
        .any(|p| p == types::PERM_WILDCARD || p == permission)
}

/// Return the union of every permission granted to `user`:
///
///   1. Role-based permissions (from config / defaults, honoring `*`)
///   2. Individual user permissions (`user.user_permissions`)
///   3. Member group permissions (OR across all groups the user belongs to)
///
/// The superadmin is returned as `["*"]` — its permission set is not
/// configurable. This is the list the frontend uses for conditional UI.
pub async fn effective_permissions(state: &AppState, user: &User) -> Vec<String> {
    use std::collections::HashSet;

    if user.role == "superadmin" || user.id == ADMIN_USER_ID {
        return vec![types::PERM_WILDCARD.to_string()];
    }

    let effective_role = if user.effective_role.is_empty() {
        user.compute_effective_role()
    } else {
        user.effective_role.as_str()
    };

    let mut granted: HashSet<String> = HashSet::new();

    // ── 1. Role-based permissions ──
    {
        let perms_map = state.role_permissions.read().await;
        match perms_map.get(effective_role) {
            Some(role_perms) => granted.extend(role_perms.iter().cloned()),
            None => {
                // Role missing from the configured map → fall back to the
                // defaults for the *effective* role.
                if let Some(defaults) = types::default_role_permissions().get(effective_role) {
                    granted.extend(defaults.iter().cloned());
                }
            }
        }
    }

    // ── 2. Individual permissions ──
    granted.extend(user.user_permissions.iter().cloned());

    // ── 3. Member group permissions (OR across all groups) ──
    if !user.group_ids.is_empty() {
        let groups = state.member_groups.read().await;
        for gid in &user.group_ids {
            if let Some(group) = groups.get(gid) {
                granted.extend(group.permissions.iter().cloned());
            }
        }
    }

    let mut result: Vec<String> = granted.into_iter().collect();
    result.sort();
    result
}

/// Like require_permission but returns a Json error response (for handlers
/// that return `Json<serde_json::Value>` instead of `Result<..., impl IntoResponse>`).
pub async fn require_permission_json(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    permission: &str,
) -> Result<(String, User), Json<serde_json::Value>> {
    let (uid, user) = match resolve_user(state, headers).await {
        Some(u) => u,
        None => {
            return Err(json_error(
                ErrorCode::AUTH_UNAUTHORIZED,
                ErrorCode::AUTH_UNAUTHORIZED.default_message(),
            ))
        }
    };
    if check_permission(state, &user, permission).await {
        Ok((uid, user))
    } else {
        state
            .log_audit(AuditEntry {
                timestamp: Utc::now(),
                user_id: uid.clone(),
                user_name: user.display_name.clone(),
                action: permission.to_string(),
                resource: String::new(),
                result: "deny".to_string(),
                reason: "权限检查未通过".to_string(),
            })
            .await;
        Err(json_error(
            ErrorCode::PERMISSION_DENIED,
            ErrorCode::PERMISSION_DENIED.default_message(),
        ))
    }
}

/// Resolve user, falling back to a caller-supplied error value when the
/// session is invalid. Lets handlers with custom response types (e.g.
/// `ClaimResponse`) reuse the unified auth path without changing their
/// external JSON shape.
pub async fn resolve_user_custom<T>(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    unauthorized: impl FnOnce() -> T,
) -> Result<(String, User), T> {
    resolve_user(state, headers).await.ok_or_else(unauthorized)
}

/// Like [`require_permission`] but on failure returns caller-supplied values
/// instead of a fixed HTTP error, preserving custom response shapes.
pub async fn require_permission_custom<T>(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    permission: &str,
    unauthorized: impl FnOnce() -> T,
    forbidden: impl FnOnce() -> T,
) -> Result<(String, User), T> {
    let (uid, user) = resolve_user_custom(state, headers, unauthorized).await?;
    if !check_permission(state, &user, permission).await {
        state
            .log_audit(AuditEntry {
                timestamp: Utc::now(),
                user_id: uid.clone(),
                user_name: user.display_name.clone(),
                action: permission.to_string(),
                resource: String::new(),
                result: "deny".to_string(),
                reason: "权限检查未通过".to_string(),
            })
            .await;
        return Err(forbidden());
    }
    Ok((uid, user))
}

// ============== Convenience Macros ==============

// ============== Axum Extractor ==============

/// Axum `FromRequestParts` extractor: resolves authenticated user from request headers.
/// Returns 401 if not logged in or session expired.
/// Usage: `auth: AuthUser` as a handler parameter.
pub struct AuthUser {
    pub user_id: String,
    pub user: User,
}

impl<S> axum::extract::FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = (StatusCode, Json<serde_json::Value>);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        let (user_id, user) = resolve_user(&state, &parts.headers).await.ok_or_else(|| {
            http_error(
                ErrorCode::AUTH_UNAUTHORIZED,
                ErrorCode::AUTH_UNAUTHORIZED.default_message(),
            )
        })?;
        Ok(AuthUser { user_id, user })
    }
}

impl AuthUser {
    /// Check that the authenticated user has the given permission.
    /// Returns 403 Forbidden if denied.
    /// Use with `?` in handlers returning `Result<..., (StatusCode, Json<Value>)>`.
    pub async fn require_perm(
        &self,
        state: &AppState,
        permission: &str,
    ) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
        if !check_permission(state, &self.user, permission).await {
            state
                .log_audit(AuditEntry {
                    timestamp: Utc::now(),
                    user_id: self.user_id.clone(),
                    user_name: self.user.display_name.clone(),
                    action: permission.to_string(),
                    resource: String::new(),
                    result: "deny".to_string(),
                    reason: "权限检查未通过".to_string(),
                })
                .await;
            Err((
                ErrorCode::PERMISSION_DENIED.status(),
                Json(serde_json::json!({
                    "success": false,
                    "code": ErrorCode::PERMISSION_DENIED.code(),
                    "message": format!("没有「{}」权限", permission),
                    "hint": ErrorCode::PERMISSION_DENIED.hint(),
                })),
            ))
        } else {
            Ok(())
        }
    }
}

// ============== Convenience Macros ==============

/// require_permission_json + early return. Usage: `let (uid, user) = req_perm!(&state, &headers, perms::ACCESS_ADMIN);`
#[macro_export]
macro_rules! req_perm {
    ($state:expr, $headers:expr, $perm:expr) => {
        match $crate::utils::require_permission_json(&$state, &$headers, $perm).await {
            Ok(u) => u,
            Err(e) => return Err(e),
        }
    };
}

/// resolve_user + early return with "未登录" JSON error. Usage: `let (uid, user) = req_user!(&state, &headers);`
#[macro_export]
macro_rules! req_user {
    ($state:expr, $headers:expr) => {
        match $crate::utils::resolve_user(&$state, &$headers).await {
            Some(u) => u,
            None => {
                return $crate::error::json_error(
                    $crate::error::ErrorCode::AUTH_UNAUTHORIZED,
                    $crate::error::ErrorCode::AUTH_UNAUTHORIZED.default_message(),
                )
            }
        }
    };
    ($state:expr, $headers:expr, $err:expr) => {
        match $crate::utils::resolve_user(&$state, &$headers).await {
            Some(u) => u,
            None => return $err,
        }
    };
}

// ============== Tests ==============

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn test_url_encode_basic() {
        // Unreserved characters should pass through unchanged
        assert_eq!(url_encode("abc123"), "abc123");
        assert_eq!(url_encode("ABCDEF"), "ABCDEF");
        assert_eq!(url_encode("-_."), "-_.");
    }

    #[test]
    fn test_url_encode_special_chars() {
        // Reserved characters should be percent-encoded
        assert_eq!(url_encode("hello world"), "hello%20world");
        assert_eq!(url_encode("a&b"), "a%26b");
        assert_eq!(url_encode("a=b"), "a%3Db");
        assert_eq!(
            url_encode("https://example.com"),
            "https%3A%2F%2Fexample.com"
        );
    }

    #[test]
    fn test_url_encode_unicode() {
        // Unicode multi-byte characters should be percent-encoded per byte
        assert_eq!(url_encode("中文"), "%E4%B8%AD%E6%96%87");
        assert_eq!(url_encode("日本語"), "%E6%97%A5%E6%9C%AC%E8%AA%9E");
        assert_eq!(url_encode("©"), "%C2%A9");
    }

    #[test]
    fn test_url_encode_mixed() {
        assert_eq!(url_encode("a b c"), "a%20b%20c");
        assert_eq!(url_encode(""), "");
        assert_eq!(url_encode("~"), "~");
    }

    #[test]
    fn test_get_token_valid_header() {
        let mut headers = HeaderMap::new();
        headers.insert("Authorization", "Bearer my-test-token".parse().unwrap());
        assert_eq!(
            get_token_from_headers(&headers),
            Some("my-test-token".to_string())
        );
    }

    #[test]
    fn test_get_token_missing_header() {
        let headers = HeaderMap::new();
        assert_eq!(get_token_from_headers(&headers), None);
    }

    #[test]
    fn test_get_token_wrong_prefix() {
        let mut headers = HeaderMap::new();
        headers.insert("Authorization", "Basic dXNlcjpwYXNz".parse().unwrap());
        assert_eq!(get_token_from_headers(&headers), None);
    }

    #[test]
    fn test_get_token_empty_bearer() {
        let mut headers = HeaderMap::new();
        headers.insert("Authorization", "Bearer ".parse().unwrap());
        assert_eq!(get_token_from_headers(&headers), Some("".to_string()));
    }
}
