use axum::{extract::State, http::StatusCode, Json};
use std::str::FromStr;
use toml_edit::{DocumentMut, Item, Value as TomlValue};

use crate::error::{json_error, ErrorCode};
use crate::state::resolve_config_path;
use crate::state::AppState;
use crate::types::{DifficultyLevel, User};
use crate::utils::AuthUser;

// ============== Config Schema ==============

/// Structure returned to the frontend
#[derive(serde::Serialize)]
pub struct ConfigResponse {
    pub server: ServerSection,
    pub admin: AdminSection,
    pub site: SiteSection,
    pub oauth: OAuthSection,
    pub backup: BackupSection,
    pub difficulty: std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub discussion_tags:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub discussion_emojis:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub permissions: std::collections::HashMap<String, Vec<String>>,
    #[serde(default)]
    pub groups: Vec<serde_json::Value>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct ServerSection {
    pub site_url: String,
    pub port: u16,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct AdminSection {
    pub password: String,
    pub display_name: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct SiteSection {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub difficulty_order: Vec<String>,
    /// 站点时区（如 "UTC+8"）
    #[serde(default)]
    pub timezone: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct OAuthSection {
    pub cp_client_id: String,
    pub cp_client_secret: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct BackupSection {
    pub interval_minutes: u64,
    pub retention_count: u64,
    #[serde(default)]
    pub backup_directory: Option<String>,
}

/// The full config payload from the frontend
#[derive(serde::Deserialize)]
pub struct UpdateConfigPayload {
    pub server: ServerSection,
    pub admin: AdminSection,
    pub site: SiteSection,
    pub oauth: OAuthSection,
    pub backup: BackupSection,
    pub difficulty: std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub discussion_tags:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub discussion_emojis:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// `None` means "not included in this request" — keep the existing value.
    /// (Other config pages save unrelated sections and must not wipe the
    /// permission settings.)
    #[serde(default)]
    pub permissions: Option<std::collections::HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub groups: Option<Vec<serde_json::Value>>,
}

fn read_config_raw() -> Result<String, String> {
    let path = resolve_config_path();
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(s),
        Err(_) => {
            // 文件不存在时返回最小默认配置，而不是报错
            Ok(r#"[server]
site_url = "http://localhost:3000"
port = 3000

[admin]
password = "admin123"
display_name = "管理员"

[oauth]
cp_client_id = ""
cp_client_secret = ""
"#
            .to_string())
        }
    }
}

fn write_config_raw(content: &str) -> Result<(), String> {
    let path = resolve_config_path();
    // 确保目录存在
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录: {}", e))?;
    }
    // Write to temp file first, then atomically rename
    let tmp = format!("{}.tmp", path.display());
    std::fs::write(&tmp, content).map_err(|e| format!("无法写入配置文件: {}", e))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("无法更新配置文件: {}", e))?;
    Ok(())
}

/// Replace the `[permissions.roles]` table, preserving explicitly empty role
/// lists (e.g. a role whose permissions were all unchecked). Empty lists must
/// be written so they are not mistaken for "missing → use defaults" on load.
fn write_roles_table(
    perms_root: &mut toml_edit::Table,
    roles: &std::collections::HashMap<String, Vec<String>>,
) {
    // Drop the legacy flat `[permissions] admin = [...]` keys so the file has
    // a single source of truth after the next save.
    let legacy_keys: Vec<String> = perms_root
        .iter()
        .filter(|(k, _)| *k != "roles" && *k != "groups")
        .map(|(k, _)| k.to_string())
        .collect();
    for k in legacy_keys {
        perms_root.remove(&k);
    }
    if let Some(roles_t) = perms_root.get_mut("roles").and_then(|s| s.as_table_mut()) {
        let keys: Vec<String> = roles_t.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            roles_t.remove(&k);
        }
    }
    if roles.is_empty() {
        return;
    }
    if perms_root.get("roles").is_none() {
        perms_root["roles"] = Item::Table(toml_edit::Table::new());
    }
    if let Some(roles_t) = perms_root.get_mut("roles").and_then(|s| s.as_table_mut()) {
        for (role, perms) in roles {
            let arr =
                toml_edit::Array::from_iter(perms.iter().map(|p| TomlValue::from(p.as_str())));
            roles_t[role] = Item::Value(TomlValue::Array(arr));
        }
    }
}

/// Replace the `[permissions.groups]` table from a JSON group list.
fn write_groups_table(perms_root: &mut toml_edit::Table, groups: &[serde_json::Value]) {
    if let Some(groups_t) = perms_root.get_mut("groups").and_then(|s| s.as_table_mut()) {
        let keys: Vec<String> = groups_t.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            groups_t.remove(&k);
        }
    }
    if groups.is_empty() {
        return;
    }
    if perms_root.get("groups").is_none() {
        perms_root["groups"] = Item::Table(toml_edit::Table::new());
    }
    if let Some(groups_t) = perms_root.get_mut("groups").and_then(|s| s.as_table_mut()) {
        for g in groups {
            let id = g.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let perms = g.get("permissions").and_then(|v| v.as_array());
            if id.is_empty() || name.is_empty() {
                continue;
            }
            let mut it = toml_edit::InlineTable::new();
            it.insert("name", toml_edit::Value::from(name));
            if let Some(arr) = perms {
                let t_arr = toml_edit::Array::from_iter(
                    arr.iter()
                        .filter_map(|v| v.as_str().map(toml_edit::Value::from)),
                );
                it.insert("permissions", toml_edit::Value::Array(t_arr));
            } else {
                it.insert(
                    "permissions",
                    toml_edit::Value::Array(toml_edit::Array::new()),
                );
            }
            groups_t[id] = Item::Value(toml_edit::Value::InlineTable(it));
        }
    }
}

/// 将角色默认权限写入 config.toml 的 [permissions.roles]（保留其他配置段）。
fn write_role_permissions_to_config(
    roles: &std::collections::HashMap<String, Vec<String>>,
) -> Result<(), String> {
    let raw = read_config_raw()?;
    let mut doc = DocumentMut::from_str(&raw).map_err(|e| format!("配置文件格式错误: {}", e))?;
    if doc.get("permissions").is_none() {
        doc["permissions"] = Item::Table(toml_edit::Table::new());
    }
    let mut roles = roles.clone();
    crate::types::normalize_role_permissions(&mut roles);
    {
        let perms_root = doc["permissions"]
            .as_table_mut()
            .ok_or_else(|| "配置文件 [permissions] 段格式错误".to_string())?;
        write_roles_table(perms_root, &roles);
    }
    write_config_raw(&doc.to_string())
}

/// Sync in-memory member_groups to [permissions.groups] in config.toml
pub(super) async fn sync_groups_to_config(state: &AppState) {
    let groups = {
        let mg = state.member_groups.read().await;
        mg.values()
            .map(|g| {
                serde_json::json!({
                    "id": g.id,
                    "name": g.name,
                    "permissions": g.permissions,
                })
            })
            .collect::<Vec<_>>()
    };
    if let Ok(raw) = read_config_raw() {
        let mut doc = match DocumentMut::from_str(&raw) {
            Ok(d) => d,
            Err(_) => return,
        };
        if doc.get("permissions").is_none() {
            doc["permissions"] = Item::Table(toml_edit::Table::new());
        }
        if let Some(perms_root) = doc.get_mut("permissions").and_then(|s| s.as_table_mut()) {
            // Only touch groups — roles stay exactly as they are.
            write_groups_table(perms_root, &groups);
        }
        let _ = write_config_raw(&doc.to_string());
    }
}

fn parse_config(raw: &str) -> Result<ConfigResponse, String> {
    let doc = DocumentMut::from_str(raw).map_err(|e| format!("配置文件格式错误: {}", e))?;

    let get_str = |section: &str, key: &str| -> String {
        doc.get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_default()
    };

    let get_u16 = |section: &str, key: &str| -> u16 {
        doc.get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_integer())
            .map(|n| n as u16)
            .unwrap_or(3000)
    };

    let get_u64 = |section: &str, key: &str, default_val: u64| -> u64 {
        doc.get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_integer())
            .map(|n| n as u64)
            .unwrap_or(default_val)
    };

    let get_array = |section: &str, key: &str| -> Vec<String> {
        doc.get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };

    // Parse difficulty levels (both sub-table [difficulty.Easy] and inline Easy = { ... })
    let mut difficulty = std::collections::HashMap::new();
    if let Some(diff_table) = doc.get("difficulty").and_then(|s| s.as_table()) {
        for (key, item) in diff_table.iter() {
            let fields = if let Some(t) = item.as_table() {
                // Sub-table format: [difficulty.Easy]
                let mut f = std::collections::HashMap::new();
                if let Some(label) = t.get("label").and_then(|v| v.as_str()) {
                    f.insert("label".to_string(), label.to_string());
                }
                if let Some(color) = t.get("color").and_then(|v| v.as_str()) {
                    f.insert("color".to_string(), color.to_string());
                }
                f
            } else if let Some(v) = item.as_value() {
                // Inline table format: Easy = { label = "...", color = "..." }
                let mut f = std::collections::HashMap::new();
                if let Some(inline) = v.as_inline_table() {
                    if let Some(label) = inline.get("label").and_then(|v| v.as_str()) {
                        f.insert("label".to_string(), label.to_string());
                    }
                    if let Some(color) = inline.get("color").and_then(|v| v.as_str()) {
                        f.insert("color".to_string(), color.to_string());
                    }
                }
                f
            } else {
                std::collections::HashMap::new()
            };
            if !fields.is_empty() {
                difficulty.insert(key.to_string(), fields);
            }
        }
    }

    // Parse discussion_tags
    let mut discussion_tags = std::collections::HashMap::new();
    if let Some(t) = doc.get("discussion_tags").and_then(|s| s.as_table()) {
        for (key, item) in t.iter() {
            let mut fields = std::collections::HashMap::new();
            if let Some(tbl) = item.as_table() {
                if let Some(v) = tbl.get("color").and_then(|v| v.as_str()) {
                    fields.insert("color".to_string(), v.to_string());
                }
                if let Some(v) = tbl.get("description").and_then(|v| v.as_str()) {
                    fields.insert("description".to_string(), v.to_string());
                }
            } else if let Some(v) = item.as_value() {
                if let Some(inline) = v.as_inline_table() {
                    if let Some(v) = inline.get("color").and_then(|v| v.as_str()) {
                        fields.insert("color".to_string(), v.to_string());
                    }
                    if let Some(v) = inline.get("description").and_then(|v| v.as_str()) {
                        fields.insert("description".to_string(), v.to_string());
                    }
                }
            }
            if !fields.is_empty() {
                discussion_tags.insert(key.to_string(), fields);
            }
        }
    }

    // Parse discussion_emojis
    let mut discussion_emojis = std::collections::HashMap::new();
    if let Some(t) = doc.get("discussion_emojis").and_then(|s| s.as_table()) {
        for (key, item) in t.iter() {
            let mut fields = std::collections::HashMap::new();
            if let Some(tbl) = item.as_table() {
                if let Some(v) = tbl.get("char").and_then(|v| v.as_str()) {
                    fields.insert("char".to_string(), v.to_string());
                }
            } else if let Some(v) = item.as_value() {
                if let Some(inline) = v.as_inline_table() {
                    if let Some(v) = inline.get("char").and_then(|v| v.as_str()) {
                        fields.insert("char".to_string(), v.to_string());
                    }
                }
            }
            if !fields.is_empty() {
                discussion_emojis.insert(key.to_string(), fields);
            }
        }
    }

    // Parse permissions (nested format: [permissions.roles], [permissions.groups])
    // with fallback to flat [permissions] for backward compat
    let mut permissions = std::collections::HashMap::new();
    let mut groups: Vec<serde_json::Value> = Vec::new();

    if let Some(perms_table) = doc.get("permissions").and_then(|s| s.as_table()) {
        // Check if we have nested [permissions.roles] format
        if let Some(roles_table) = perms_table.get("roles").and_then(|s| s.as_table()) {
            for (role, item) in roles_table.iter() {
                let perms: Vec<String> = if let Some(arr) = item.as_array() {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                } else if let Some(v) = item.as_value() {
                    v.as_str().map(|s| vec![s.to_string()]).unwrap_or_default()
                } else {
                    continue;
                };
                // Keep explicitly empty role lists: they mean "this role has
                // no permissions" and must not fall back to the defaults.
                permissions.insert(role.to_string(), perms);
            }
        } else {
            // Fallback: flat [permissions] format (old)
            for (role, item) in perms_table.iter() {
                if role == "roles" || role == "groups" {
                    continue;
                }
                let perms: Vec<String> = if let Some(arr) = item.as_array() {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                } else if let Some(v) = item.as_value() {
                    v.as_str().map(|s| vec![s.to_string()]).unwrap_or_default()
                } else {
                    continue;
                };
                permissions.insert(role.to_string(), perms);
            }
        }

        // Parse groups
        if let Some(groups_table) = perms_table.get("groups").and_then(|s| s.as_table()) {
            for (uuid, item) in groups_table.iter() {
                let mut name = String::new();
                let mut group_perms: Vec<String> = Vec::new();
                if let Some(tbl) = item.as_table() {
                    if let Some(n) = tbl.get("name").and_then(|v| v.as_str()) {
                        name = n.to_string();
                    }
                    if let Some(arr) = tbl.get("permissions").and_then(|v| v.as_array()) {
                        group_perms = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect();
                    }
                } else if let Some(v) = item.as_value() {
                    if let Some(inline) = v.as_inline_table() {
                        if let Some(n) = inline.get("name").and_then(|v| v.as_str()) {
                            name = n.to_string();
                        }
                        if let Some(arr) = inline.get("permissions").and_then(|v| v.as_array()) {
                            group_perms = arr
                                .iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect();
                        }
                    }
                }
                if !name.is_empty() {
                    groups.push(serde_json::json!({
                        "id": uuid,
                        "name": name,
                        "permissions": group_perms,
                    }));
                }
            }
        }
    }

    Ok(ConfigResponse {
        server: ServerSection {
            site_url: get_str("server", "site_url"),
            port: get_u16("server", "port"),
        },
        admin: AdminSection {
            password: get_str("admin", "password"),
            display_name: get_str("admin", "display_name"),
        },
        site: SiteSection {
            name: get_str("site", "name"),
            title: {
                let t = get_str("site", "title");
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            },
            difficulty_order: get_array("site", "difficulty_order"),
            timezone: {
                let t = get_str("site", "timezone");
                if t.trim().is_empty() {
                    "UTC+8".to_string()
                } else {
                    t
                }
            },
        },
        oauth: OAuthSection {
            cp_client_id: get_str("oauth", "cp_client_id"),
            cp_client_secret: get_str("oauth", "cp_client_secret"),
        },
        backup: BackupSection {
            interval_minutes: get_u64("backup", "interval_minutes", 60),
            retention_count: get_u64("backup", "retention_count", 48),
            backup_directory: {
                let v = get_str("backup", "backup_directory");
                if v.is_empty() {
                    None
                } else {
                    Some(v)
                }
            },
        },
        difficulty,
        discussion_tags,
        discussion_emojis,
        permissions,
        groups,
    })
}

fn apply_config(raw: &str, payload: &UpdateConfigPayload) -> Result<String, String> {
    let mut doc = DocumentMut::from_str(raw).map_err(|e| format!("配置文件格式错误: {}", e))?;

    let set_str = |table: &mut toml_edit::Table, key: &str, value: &str| {
        table[key] = Item::Value(TomlValue::from(value));
    };
    let set_u16 = |table: &mut toml_edit::Table, key: &str, value: u16| {
        table[key] = Item::Value(TomlValue::from(value as i64));
    };
    let set_u64 = |table: &mut toml_edit::Table, key: &str, value: u64| {
        table[key] = Item::Value(TomlValue::from(value as i64));
    };

    if let Some(t) = doc.get_mut("server").and_then(|s| s.as_table_mut()) {
        set_str(t, "site_url", &payload.server.site_url);
        set_u16(t, "port", payload.server.port);
    }
    if let Some(t) = doc.get_mut("admin").and_then(|s| s.as_table_mut()) {
        set_str(t, "password", &payload.admin.password);
        set_str(t, "display_name", &payload.admin.display_name);
    }
    if !doc.contains_key("site")
        && (!payload.site.name.trim().is_empty()
            || !payload.site.timezone.trim().is_empty()
            || !payload.site.difficulty_order.is_empty()
            || payload
                .site
                .title
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()))
    {
        doc["site"] = Item::Table(toml_edit::Table::new());
    }
    if let Some(t) = doc.get_mut("site").and_then(|s| s.as_table_mut()) {
        set_str(t, "name", &payload.site.name);
        match &payload.site.title {
            Some(title) if !title.trim().is_empty() => set_str(t, "title", title.trim()),
            _ => {
                t.remove("title");
            }
        }
        // Write difficulty_order array
        if payload.site.difficulty_order.is_empty() {
            t.remove("difficulty_order");
        } else {
            let arr = toml_edit::Array::from_iter(
                payload
                    .site
                    .difficulty_order
                    .iter()
                    .map(|s| toml_edit::Value::from(s.as_str())),
            );
            t["difficulty_order"] = Item::Value(toml_edit::Value::Array(arr));
        }
        // Write timezone
        if payload.site.timezone.trim().is_empty() {
            t.remove("timezone");
        } else {
            set_str(t, "timezone", payload.site.timezone.trim());
        }
    }
    if let Some(t) = doc.get_mut("oauth").and_then(|s| s.as_table_mut()) {
        set_str(t, "cp_client_id", &payload.oauth.cp_client_id);
        set_str(t, "cp_client_secret", &payload.oauth.cp_client_secret);
    }

    // Write backup section
    if !doc.contains_key("backup") {
        doc["backup"] = Item::Table(toml_edit::Table::new());
    }
    if let Some(t) = doc.get_mut("backup").and_then(|s| s.as_table_mut()) {
        set_u64(t, "interval_minutes", payload.backup.interval_minutes);
        set_u64(t, "retention_count", payload.backup.retention_count);
        if let Some(dir) = &payload.backup.backup_directory {
            if !dir.trim().is_empty() {
                set_str(t, "backup_directory", dir.trim());
            } else {
                t.remove("backup_directory");
            }
        } else {
            t.remove("backup_directory");
        }
    }

    // Write difficulty levels — remove old ones first, then add new
    if let Some(old_diff) = doc.get_mut("difficulty").and_then(|s| s.as_table_mut()) {
        let keys: Vec<String> = old_diff.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            old_diff.remove(&k);
        }
    }
    for (name, fields) in &payload.difficulty {
        let mut level = toml_edit::InlineTable::new();
        level.insert(
            "label",
            toml_edit::Value::from(fields.get("label").map(|s| s.as_str()).unwrap_or(name)),
        );
        level.insert(
            "color",
            toml_edit::Value::from(fields.get("color").map(|s| s.as_str()).unwrap_or("#888888")),
        );
        if let Some(t) = doc.get_mut("difficulty").and_then(|s| s.as_table_mut()) {
            t[name] = toml_edit::Item::Value(toml_edit::Value::InlineTable(level));
        }
    }

    // Write discussion_tags — remove old, add new
    // 确保段存在（默认配置模板可能没有此段）
    if !doc.contains_key("discussion_tags") {
        doc["discussion_tags"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    if let Some(t) = doc
        .get_mut("discussion_tags")
        .and_then(|s| s.as_table_mut())
    {
        let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            t.remove(&k);
        }
    }
    for (name, fields) in &payload.discussion_tags {
        let mut it = toml_edit::InlineTable::new();
        if let Some(v) = fields.get("color") {
            it.insert("color", toml_edit::Value::from(v.as_str()));
        }
        if let Some(v) = fields.get("description") {
            it.insert("description", toml_edit::Value::from(v.as_str()));
        }
        if let Some(t) = doc
            .get_mut("discussion_tags")
            .and_then(|s| s.as_table_mut())
        {
            t[name] = toml_edit::Item::Value(toml_edit::Value::InlineTable(it));
        }
    }

    // Write discussion_emojis — remove old, add new
    // 确保段存在
    if !doc.contains_key("discussion_emojis") {
        doc["discussion_emojis"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    if let Some(t) = doc
        .get_mut("discussion_emojis")
        .and_then(|s| s.as_table_mut())
    {
        let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            t.remove(&k);
        }
    }
    for (name, fields) in &payload.discussion_emojis {
        let mut it = toml_edit::InlineTable::new();
        if let Some(v) = fields.get("char") {
            it.insert("char", toml_edit::Value::from(v.as_str()));
        }
        if let Some(t) = doc
            .get_mut("discussion_emojis")
            .and_then(|s| s.as_table_mut())
        {
            t[name] = toml_edit::Item::Value(toml_edit::Value::InlineTable(it));
        }
    }

    // Write permissions — replace the mapping only when the request actually
    // included it. Other config pages save unrelated sections and omit
    // `permissions`/`groups`; those saves must not wipe role/group grants.
    if payload.permissions.is_some() || payload.groups.is_some() {
        if doc.get("permissions").is_none() {
            doc["permissions"] = Item::Table(toml_edit::Table::new());
        }
        let perms_root = doc["permissions"].as_table_mut().unwrap();
        if let Some(permissions) = &payload.permissions {
            // An empty map means "not provided" (legacy clients); an
            // explicitly empty per-role list is still preserved below.
            if !permissions.is_empty() {
                let mut permissions = permissions.clone();
                crate::types::normalize_role_permissions(&mut permissions);
                write_roles_table(perms_root, &permissions);
            }
        }
        if let Some(groups) = &payload.groups {
            write_groups_table(perms_root, groups);
        }
    }

    Ok(doc.to_string())
}

// ============== Endpoints ==============

/// GET /api/admin/config
/// Superadmin only — returns current config as JSON
pub async fn get_config(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    auth.require_perm(&state, crate::types::perms::ACCESS_ADMIN)
        .await?;

    let raw = match read_config_raw() {
        Ok(s) => s,
        Err(e) => return Ok(json_error(ErrorCode::SITE_CONFIG_INVALID, e)),
    };

    let mut config = match parse_config(&raw) {
        Ok(c) => c,
        Err(e) => return Ok(json_error(ErrorCode::SITE_CONFIG_INVALID, e)),
    };
    // The file may have no explicit role map yet (or be missing the
    // superadmin entry). Return the effective in-memory map instead so the
    // admin UI never renders an empty permission tree that would then be
    // saved back and wipe the real permissions.
    if config.permissions.is_empty() {
        config.permissions = state.role_permissions.read().await.clone();
    }
    crate::types::normalize_role_permissions(&mut config.permissions);
    if config.groups.is_empty() {
        let groups = state.member_groups.read().await;
        if !groups.is_empty() {
            config.groups = groups
                .values()
                .map(|g| {
                    serde_json::json!({
                        "id": g.id,
                        "name": g.name,
                        "permissions": g.permissions,
                    })
                })
                .collect();
        }
    }

    Ok(Json(serde_json::json!({"success": true, "config": config})))
}

/// PUT /api/admin/config
/// access_admin permission required — updates config.toml
pub async fn update_config(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(payload): Json<UpdateConfigPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    auth.require_perm(&state, crate::types::perms::ACCESS_ADMIN)
        .await?;

    // Validate
    if payload.server.site_url.trim().is_empty() {
        return Ok(json_error(
            ErrorCode::SITE_CONFIG_INVALID,
            "站点URL不能为空",
        ));
    }

    // Validate admin password is not empty
    if payload.admin.password.trim().is_empty() {
        return Ok(json_error(
            ErrorCode::SITE_CONFIG_INVALID,
            "管理员密码不能为空",
        ));
    }

    // Validate admin display_name uniqueness: no user's display_name or username matches
    {
        let admin_dn = payload.admin.display_name.trim();
        if !admin_dn.is_empty() {
            let users = state.users.read().await;
            let is_taken = users
                .values()
                .any(|u| u.id != "admin" && (u.display_name == admin_dn || u.username == admin_dn));
            if is_taken {
                return Ok(json_error(
                    ErrorCode::VALIDATION_NAME_TAKEN,
                    "管理员显示名称已被其他人使用",
                ));
            }
        }
    }

    let raw = match read_config_raw() {
        Ok(s) => s,
        Err(e) => return Ok(json_error(ErrorCode::SITE_CONFIG_INVALID, e)),
    };

    let updated = match apply_config(&raw, &payload) {
        Ok(s) => s,
        Err(e) => return Ok(json_error(ErrorCode::SITE_CONFIG_INVALID, e)),
    };

    match write_config_raw(&updated) {
        Ok(_) => {
            // Also update in-memory difficulty so it applies immediately
            let mut levels = std::collections::HashMap::new();
            for (name, fields) in &payload.difficulty {
                levels.insert(
                    name.clone(),
                    DifficultyLevel {
                        label: fields.get("label").cloned().unwrap_or_else(|| name.clone()),
                        color: fields
                            .get("color")
                            .cloned()
                            .unwrap_or_else(|| "#888888".to_string()),
                    },
                );
            }
            if !levels.is_empty() {
                *state.difficulty.write().await = crate::types::DifficultyConfig { levels };
            }
            // Also update difficulty_order in-memory so it applies immediately
            if !payload.site.difficulty_order.is_empty() {
                *state.difficulty_order.write().await = payload.site.difficulty_order.clone();
            }
            // Also update site timezone in-memory so it applies immediately
            if !payload.site.timezone.trim().is_empty() {
                *state.site_timezone.write().await = payload.site.timezone.trim().to_string();
            }
            // Update in-memory discussion_tags and discussion_emojis immediately
            {
                let mut tags = state.discussion_tags.write().await;
                tags.clear();
                for (name, fields) in &payload.discussion_tags {
                    tags.insert(
                        name.clone(),
                        crate::types::DiscussionTag {
                            id: name.clone(),
                            name: name.clone(),
                            color: fields
                                .get("color")
                                .cloned()
                                .unwrap_or_else(|| "#888888".to_string()),
                            description: fields.get("description").cloned().unwrap_or_default(),
                            admin_only: fields
                                .get("admin_only")
                                .and_then(|v| v.parse::<bool>().ok())
                                .unwrap_or(false),
                        },
                    );
                }
            }
            {
                let mut emojis = state.discussion_emojis.write().await;
                emojis.clear();
                for (name, fields) in &payload.discussion_emojis {
                    if let Some(ch) = fields.get("char") {
                        emojis.insert(
                            name.clone(),
                            crate::types::DiscussionEmoji {
                                id: name.clone(),
                                name: name.clone(),
                                char: ch.clone(),
                            },
                        );
                    }
                }
            }
            // Reload role→permissions in-memory. Only when the request
            // included them — saves from other config pages omit the field
            // and must leave the current grants untouched.
            if let Some(permissions) = &payload.permissions {
                if !permissions.is_empty() {
                    let mut normalized = permissions.clone();
                    crate::types::normalize_role_permissions(&mut normalized);
                    *state.role_permissions.write().await = normalized;
                }
            }
            // Sync member_groups in-memory from payload.groups
            if let Some(groups) = &payload.groups {
                let mut mg = state.member_groups.write().await;
                mg.clear();
                for g in groups {
                    let id = g
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let name = g
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let perms: Vec<String> = g
                        .get("permissions")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !id.is_empty() && !name.is_empty() {
                        mg.insert(
                            id.clone(),
                            crate::types::MemberGroup {
                                id,
                                name,
                                permissions: perms,
                            },
                        );
                    }
                }
            }
            // Update in-memory backup_directory immediately if changed
            *state.backup_directory.write().await = payload.backup.backup_directory.clone();
            Ok(Json(
                serde_json::json!({"success": true, "message": "配置已保存，立即生效"}),
            ))
        }
        Err(e) => Ok(json_error(ErrorCode::EXPORT_FAILED, e)),
    }
}

/// POST /api/admin/permissions/reset
/// 将基本权限恢复为系统默认：角色权限恢复默认映射，成员组与成员个人权限清空。
pub async fn reset_permissions(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    auth.require_perm(&state, crate::types::PERM_WILDCARD)
        .await?;

    let defaults = crate::types::default_role_permissions();

    // 1. 角色权限恢复默认
    *state.role_permissions.write().await = defaults.clone();

    // 2. 成员组权限清空（保留成员组本身）
    {
        let mut groups = state.member_groups.write().await;
        for group in groups.values_mut() {
            group.permissions.clear();
        }
    }

    // 3. 成员个人额外权限清空
    {
        let users: Vec<User> = state.users.read().await.values().cloned().collect();
        for mut user in users {
            if !user.user_permissions.is_empty() {
                user.user_permissions.clear();
                state.upsert_user(&user).await;
            }
        }
    }

    // 4. 持久化：写入默认角色权限到 config.toml，并同步成员组
    if let Err(e) = write_role_permissions_to_config(&defaults) {
        return Ok(json_error(ErrorCode::SITE_CONFIG_INVALID, e));
    }
    sync_groups_to_config(&state).await;

    Ok(Json(
        serde_json::json!({"success": true, "message": "基本权限已恢复为默认设置"}),
    ))
}

// ============== Admin Initialization ==============

#[derive(serde::Deserialize)]
pub struct InitAdminPayload {
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub password: String,
}

/// GET /api/admin/init-status
/// No auth required — returns whether admin initialization is needed.
pub async fn init_admin_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    // Check if config admin.password is set and non-empty
    let raw = read_config_raw().unwrap_or_default();
    let config_pw_set = {
        let doc = raw.parse::<toml_edit::DocumentMut>().ok();
        doc.and_then(|d| {
            d.get("admin")
                .and_then(|s| s.get("password"))
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
        })
        .unwrap_or(false)
    };

    // Check if admin user has password_hash set
    let user_has_hash = {
        let users = state.users.read().await;
        users
            .get(crate::state::ADMIN_USER_ID)
            .and_then(|u| u.password_hash.as_ref())
            .map(|h| !h.is_empty())
            .unwrap_or(false)
    };

    let initialized = config_pw_set || user_has_hash;

    Json(serde_json::json!({"initialized": initialized}))
}

/// POST /api/admin/init
/// No auth required, only works when NOT initialized.
/// Sets up the admin user with a password and display name.
pub async fn init_admin(
    State(state): State<AppState>,
    Json(payload): Json<InitAdminPayload>,
) -> Json<serde_json::Value> {
    // Check not already initialized
    let raw = read_config_raw().unwrap_or_default();
    let already_initialized = {
        let doc = raw.parse::<toml_edit::DocumentMut>().ok();
        let config_pw = doc
            .and_then(|d| {
                d.get("admin")
                    .and_then(|s| s.get("password"))
                    .and_then(|v| v.as_str())
                    .map(|s| !s.trim().is_empty())
            })
            .unwrap_or(false);
        if config_pw {
            true
        } else {
            let users = state.users.read().await;
            users
                .get(crate::state::ADMIN_USER_ID)
                .and_then(|u| u.password_hash.as_ref())
                .map(|h| !h.is_empty())
                .unwrap_or(false)
        }
    };

    if already_initialized {
        return json_error(
            ErrorCode::VALIDATION_INVALID,
            "管理员已初始化，无法重复初始化",
        );
    }

    // Validate password and display_name
    if payload.password.trim().is_empty() {
        return json_error(ErrorCode::VALIDATION_INVALID, "密码不能为空");
    }
    if payload.display_name.trim().is_empty() {
        return json_error(ErrorCode::VALIDATION_INVALID, "显示名称不能为空");
    }

    // Hash password
    let password_hash = match bcrypt::hash(&payload.password, bcrypt::DEFAULT_COST) {
        Ok(h) => h,
        Err(e) => {
            return json_error(ErrorCode::INTERNAL_ERROR, format!("密码加密失败: {}", e));
        }
    };

    // Read config, update admin.password + admin.display_name, write config
    let updated_config = {
        let mut doc = match raw.parse::<toml_edit::DocumentMut>() {
            Ok(d) => d,
            Err(e) => {
                return json_error(
                    ErrorCode::SITE_CONFIG_INVALID,
                    format!("配置文件格式错误: {}", e),
                );
            }
        };
        if let Some(t) = doc.get_mut("admin").and_then(|s| s.as_table_mut()) {
            t["password"] = toml_edit::Item::Value(toml_edit::Value::from(&payload.password));
            t["display_name"] =
                toml_edit::Item::Value(toml_edit::Value::from(payload.display_name.trim()));
        }
        doc.to_string()
    };

    if let Err(e) = write_config_raw(&updated_config) {
        return json_error(ErrorCode::EXPORT_FAILED, format!("写入配置文件失败: {}", e));
    }

    // Update admin user in memory and SQLite
    let admin_name_changed: bool;
    {
        let mut users = state.users.write().await;
        if let Some(admin_user) = users.get_mut(crate::state::ADMIN_USER_ID) {
            let old_display_name = admin_user.display_name.clone();
            admin_user.display_name = payload.display_name.trim().to_string();
            admin_name_changed = admin_user.display_name != old_display_name;
            if let Some(url) = &payload.avatar_url {
                if !url.trim().is_empty() {
                    admin_user.avatar_url = Some(url.trim().to_string());
                }
            }
            admin_user.password_hash = Some(password_hash.clone());
            // Clone for SQLite update
            let updated_user = admin_user.clone();
            // Release lock before SQLite call
            drop(users);

            // Write to SQLite using upsert_user
            state.upsert_user(&updated_user).await;
        } else {
            drop(users);
            return json_error(ErrorCode::INTERNAL_ERROR, "系统错误：找不到管理员用户");
        }
    }

    // 管理员显示名称变更后，同步题目中的作者/验题人显示名快照
    if admin_name_changed {
        state
            .sync_problem_user_display_name(
                crate::state::ADMIN_USER_ID,
                payload.display_name.trim(),
            )
            .await;
    }

    // Update in-memory state.admin_password for immediate effect
    // Arc<RwLock> allows cross-clone sharing
    *state.admin_password.write().await = payload.password.clone();

    // Ensure admin is a team member
    {
        let members = state.team_members.read().await;
        if !members
            .values()
            .any(|m| m.user_id == crate::state::ADMIN_USER_ID)
        {
            drop(members);
            state
                .insert_team_member(&crate::types::TeamMember {
                    id: crate::state::ADMIN_USER_ID.to_string(),
                    user_id: crate::state::ADMIN_USER_ID.to_string(),
                    joined_at: chrono::Utc::now().format("%Y-%m-%d").to_string(),
                })
                .await;
        }
    }

    Json(serde_json::json!({
        "success": true,
        "message": "管理员已初始化"
    }))
}

/// POST /api/admin/restart
/// access_admin permission required — restarts the mcguffin service
pub async fn restart_service(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    auth.require_perm(&state, crate::types::perms::ACCESS_ADMIN)
        .await?;

    // Spawn restart in background — this will restart the service after we respond
    tokio::spawn(async {
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
        let _ = std::process::Command::new("systemctl")
            .arg("restart")
            .arg("mcguffin")
            .status();
    });

    Ok(Json(
        serde_json::json!({"success": true, "message": "服务正在重启..."}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_CONFIG: &str = r#"
[server]
site_url = "https://example.com"
port = 3000

[admin]
password = "pw"
display_name = "管理员"

[oauth]
cp_client_id = ""
cp_client_secret = ""

[permissions.roles]
superadmin = ["*"]
admin = ["view_team", "access_admin"]
member = ["view_public_problems"]

[permissions.groups."group-1"]
name = "出题组"
permissions = ["submit_problem"]
"#;

    /// Build an `UpdateConfigPayload` from JSON so tests only need to spell
    /// out the fields relevant to the case.
    fn payload(extra: serde_json::Value) -> UpdateConfigPayload {
        let mut base = serde_json::json!({
            "server": {"site_url": "https://example.com", "port": 3000},
            "admin": {"password": "pw", "display_name": "管理员"},
            "site": {"name": "McGuffin"},
            "oauth": {"cp_client_id": "", "cp_client_secret": ""},
            "backup": {"interval_minutes": 60, "retention_count": 48},
            "difficulty": {},
            "discussion_tags": {},
            "discussion_emojis": {},
        });
        if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                b.insert(k.clone(), v.clone());
            }
        }
        serde_json::from_value(base).expect("valid UpdateConfigPayload")
    }

    #[test]
    fn test_saving_unrelated_config_preserves_permissions() {
        // AdminConfigPage / AdminDiscussionsPage save payloads that omit
        // `permissions` and `groups` entirely.
        let updated = apply_config(BASE_CONFIG, &payload(serde_json::json!({}))).unwrap();
        let parsed = parse_config(&updated).unwrap();
        assert_eq!(
            parsed.permissions.get("admin"),
            Some(&vec!["view_team".to_string(), "access_admin".to_string()])
        );
        assert_eq!(
            parsed.permissions.get("member"),
            Some(&vec!["view_public_problems".to_string()])
        );
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0]["name"], "出题组");

        // The raw TOML on disk keeps the roles/groups too.
        assert!(updated.contains("[permissions.roles]"));
        assert!(updated.contains("group-1"));
    }

    #[test]
    fn test_saving_role_permissions_keeps_empty_roles_and_superadmin_wildcard() {
        // admin unchecked every permission; superadmin omitted by mistake.
        let updated = apply_config(
            BASE_CONFIG,
            &payload(serde_json::json!({
                "permissions": {
                    "admin": [],
                    "member": ["view_showcase"],
                }
            })),
        )
        .unwrap();
        let parsed = parse_config(&updated).unwrap();
        assert_eq!(parsed.permissions.get("admin"), Some(&Vec::new()));
        assert_eq!(
            parsed.permissions.get("member"),
            Some(&vec!["view_showcase".to_string()])
        );
        // The superadmin wildcard can never be stripped by a save payload.
        assert!(parsed
            .permissions
            .get("superadmin")
            .is_some_and(|p| p.iter().any(|p| p == "*")));
        // Saving roles alone must keep the groups table intact.
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0]["name"], "出题组");
    }

    #[test]
    fn test_saving_groups_only_preserves_roles() {
        let updated = apply_config(
            BASE_CONFIG,
            &payload(serde_json::json!({
                "groups": []
            })),
        )
        .unwrap();
        let parsed = parse_config(&updated).unwrap();
        assert_eq!(
            parsed.permissions.get("admin"),
            Some(&vec!["view_team".to_string(), "access_admin".to_string()])
        );
        assert!(parsed.groups.is_empty());
    }

    #[test]
    fn test_apply_config_migrates_legacy_flat_permissions() {
        let legacy = r#"
[server]
site_url = "https://example.com"
[admin]
password = "pw"
display_name = "管理员"
[oauth]
cp_client_id = ""
cp_client_secret = ""

[permissions]
admin = ["view_team"]
member = ["view_public_problems"]
"#;
        let updated = apply_config(
            legacy,
            &payload(serde_json::json!({
                "permissions": {"admin": ["view_team", "access_admin"]}
            })),
        )
        .unwrap();
        let parsed = parse_config(&updated).unwrap();
        assert_eq!(
            parsed.permissions.get("admin"),
            Some(&vec!["view_team".to_string(), "access_admin".to_string()])
        );
        // The legacy flat keys are gone after the rewrite.
        let doc = DocumentMut::from_str(&updated).unwrap();
        let perms_table = doc.get("permissions").unwrap().as_table().unwrap();
        assert!(perms_table.get("roles").is_some());
        assert!(perms_table.get("admin").is_none());
    }
}
