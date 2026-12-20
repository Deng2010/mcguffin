use serde::Deserialize;
use std::collections::HashMap;

/// Top-level app config, read from /usr/share/mcguffin/config.toml
#[derive(Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub admin: AdminConfig,
    #[serde(default)]
    pub site: SiteConfig,
    pub oauth: OAuthConfig,
    #[serde(default)]
    pub difficulty: HashMap<String, HashMap<String, String>>,
    /// Discussion tags: name → { color, description }
    #[serde(default)]
    pub discussion_tags: HashMap<String, HashMap<String, String>>,
    /// Discussion emojis: name → { char }
    #[serde(default)]
    pub discussion_emojis: HashMap<String, HashMap<String, String>>,
    /// `[permissions]` section: role→permission mapping plus permission groups.
    #[serde(default, deserialize_with = "deserialize_permissions")]
    pub permissions: PermissionConfig,
}

/// Parsed `[permissions]` section.
#[derive(Default, Debug, Clone)]
pub struct PermissionConfig {
    /// Role→permissions map. `superadmin = ["*"]` means all permissions.
    /// Example: `[permissions.roles.admin] = ["view_team", "manage_team", ...]`
    pub roles: HashMap<String, Vec<String>>,
    /// Group permissions: uuid → { name, permissions }
    /// Example: `[permissions.groups."uuid"] = { name = "出题组", permissions = ["submit_problem"] }`
    pub groups: HashMap<String, HashMap<String, serde_json::Value>>,
}

fn deserialize_permissions<'de, D>(deserializer: D) -> Result<PermissionConfig, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = toml::Value::deserialize(deserializer)?;
    Ok(permission_config_from_toml(&value))
}

/// Parse the `[permissions]` TOML table into roles + groups.
///
/// The canonical format written by the app is nested:
///
/// ```toml
/// [permissions.roles]
/// admin = ["view_team", "access_admin"]
///
/// [permissions.groups."<uuid>"]
/// name = "出题组"
/// permissions = ["submit_problem"]
/// ```
///
/// Older configs used a flat `[permissions]` table (`admin = [...]`); keep
/// accepting that too. Previously a plain `HashMap<String, Vec<String>>`
/// deserializer silently failed on the nested format (the `roles` key holds a
/// table, not an array) and returned an empty map, so saved role permissions
/// were ignored after every restart. Groups were looked up under a
/// non-existent top-level `permission_groups` key and were always empty after
/// a restart.
fn permission_config_from_toml(value: &toml::Value) -> PermissionConfig {
    let Some(table) = value.as_table() else {
        return PermissionConfig::default();
    };
    let parse = |v: &toml::Value| -> Option<Vec<String>> {
        match v {
            toml::Value::Array(arr) => Some(
                arr.iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect(),
            ),
            toml::Value::String(s) => Some(vec![s.clone()]),
            _ => None,
        }
    };
    let mut config = PermissionConfig::default();

    if let Some(roles) = table.get("roles").and_then(|v| v.as_table()) {
        for (role, v) in roles {
            if let Some(perms) = parse(v) {
                config.roles.insert(role.clone(), perms);
            }
        }
    } else {
        // Legacy flat format: [permissions] admin = [...]
        for (role, v) in table {
            if role == "roles" || role == "groups" {
                continue;
            }
            if let Some(perms) = parse(v) {
                config.roles.insert(role.clone(), perms);
            }
        }
    }

    if let Some(groups) = table.get("groups").and_then(|v| v.as_table()) {
        for (id, group) in groups {
            let Some(fields) = group.as_table() else {
                continue;
            };
            let mut parsed = HashMap::new();
            for (key, v) in fields {
                if let Ok(json) = serde_json::to_value(v) {
                    parsed.insert(key.clone(), json);
                }
            }
            config.groups.insert(id.clone(), parsed);
        }
    }

    config
}

#[derive(Deserialize)]
pub struct ServerConfig {
    pub site_url: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

fn default_port() -> u16 {
    3000
}

#[derive(Deserialize)]
pub struct AdminConfig {
    pub password: String,
    #[serde(default = "default_admin_display_name")]
    pub display_name: String,
}

fn default_admin_display_name() -> String {
    "管理员".to_string()
}

#[derive(Deserialize, Default)]
pub struct SiteConfig {
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub difficulty_order: Option<Vec<String>>,
    /// 站点时区（如 "UTC+8"、"UTC-5:30"），用于解释比赛时间。
    #[serde(default)]
    pub timezone: Option<String>,
}

#[derive(Deserialize)]
pub struct OAuthConfig {
    pub cp_client_id: String,
    pub cp_client_secret: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct DifficultyLevel {
    pub label: String,
    pub color: String,
}

/// Config.toml [difficulty] section: structured as table with level names as keys
/// Example:
///   [difficulty.Easy]
///   label = "简单"
///   color = "#22c55e"
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct DifficultyConfig {
    #[serde(flatten)]
    pub levels: HashMap<String, DifficultyLevel>,
}

impl Default for DifficultyConfig {
    fn default() -> Self {
        let mut levels = HashMap::new();
        levels.insert(
            "Easy".to_string(),
            DifficultyLevel {
                label: "简单".to_string(),
                color: "#22c55e".to_string(),
            },
        );
        levels.insert(
            "Medium".to_string(),
            DifficultyLevel {
                label: "中等".to_string(),
                color: "#f59e0b".to_string(),
            },
        );
        levels.insert(
            "Hard".to_string(),
            DifficultyLevel {
                label: "困难".to_string(),
                color: "#ef4444".to_string(),
            },
        );
        Self { levels }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_difficulty_config_default() {
        let config = DifficultyConfig::default();
        assert_eq!(config.levels.len(), 3);
        assert!(config.levels.contains_key("Easy"));
        assert!(config.levels.contains_key("Medium"));
        assert!(config.levels.contains_key("Hard"));
        assert_eq!(config.levels.get("Easy").unwrap().label, "简单");
        assert_eq!(config.levels.get("Medium").unwrap().color, "#f59e0b");
    }

    #[test]
    fn test_server_config_defaults() {
        let toml_str = r#"
[server]
site_url = "https://example.com"
[admin]
password = "pass"
[oauth]
cp_client_id = "id"
cp_client_secret = "secret"
"#;
        let config: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.server.site_url, "https://example.com");
        assert_eq!(config.server.port, 3000); // default
        assert_eq!(config.admin.password, "pass");
        assert_eq!(config.site.name, None); // default
    }

    #[test]
    fn test_app_config_with_difficulty() {
        let toml_str = r##"
[server]
site_url = "https://example.com"
[admin]
password = "pass"
[oauth]
cp_client_id = "id"
cp_client_secret = "secret"

[difficulty.Easy]
label = "简单"
color = "#22c55e"
[difficulty.Hard]
label = "困难"
color = "#ef4444"
"##;
        let config: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.difficulty.len(), 2);
        assert_eq!(
            config.difficulty.get("Easy").unwrap().get("label").unwrap(),
            "简单"
        );
    }

    #[test]
    fn test_app_config_parses_nested_role_permissions() {
        let toml_str = r#"
[server]
site_url = "https://example.com"
[admin]
password = "pass"
[oauth]
cp_client_id = "id"
cp_client_secret = "secret"

[permissions.roles]
superadmin = ["*"]
admin = ["view_team", "access_admin"]
member = []

[permissions.groups."group-1"]
name = "出题组"
permissions = ["submit_problem"]
"#;
        let config: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.permissions.roles.get("superadmin"),
            Some(&vec!["*".to_string()])
        );
        assert_eq!(
            config.permissions.roles.get("admin"),
            Some(&vec!["view_team".to_string(), "access_admin".to_string()])
        );
        // An explicitly empty role must be kept (not confused with "missing",
        // which would fall back to the default permissions).
        assert_eq!(config.permissions.roles.get("member"), Some(&Vec::new()));
        assert_eq!(
            config
                .permissions
                .groups
                .get("group-1")
                .and_then(|g| g.get("name"))
                .and_then(|v| v.as_str()),
            Some("出题组")
        );
    }

    #[test]
    fn test_app_config_parses_legacy_flat_role_permissions() {
        let toml_str = r#"
[server]
site_url = "https://example.com"
[admin]
password = "pass"
[oauth]
cp_client_id = "id"
cp_client_secret = "secret"

[permissions]
admin = ["view_team"]
member = ["view_public_problems"]
"#;
        let config: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.permissions.roles.get("admin"),
            Some(&vec!["view_team".to_string()])
        );
        assert_eq!(
            config.permissions.roles.get("member"),
            Some(&vec!["view_public_problems".to_string()])
        );
        assert!(!config.permissions.roles.contains_key("groups"));
    }
}
