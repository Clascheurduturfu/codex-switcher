//! Claude Desktop & Claude Code CLI auth swapping, OAuth refresh, process control, quota & warmup

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde_json::{json, Value};

use crate::providers::storage::{
    load_provider_accounts, save_provider_accounts, update_provider_account_credentials,
};
use crate::providers::types::{
    KillProviderProcessesResult, ProviderCredentials, ProviderKind, ProviderProcessInfo,
    ProviderStoredAccount,
};
use crate::types::UsageInfo;

const CLAUDE_KEYCHAIN_SERVICE: &str = "Claude Code-credentials";
const CLAUDE_OAUTH_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const CLAUDE_OAUTH_TOKEN_URL: &str = "https://console.anthropic.com/v1/oauth/token";
const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CLAUDE_MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const CLAUDE_OAUTH_BETA_HEADER: &str = "oauth-2025-04-20";
const CLAUDE_USER_AGENT: &str = "claude-code/2.1.0";

const DESKTOP_CONFIG_AUTH_KEYS: &[&str] = &[
    "lastKnownAccountUuid",
    "oauth:tokenCache",
    "bootSideSessions",
];

fn claude_credentials_file() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home.join(".claude").join(".credentials.json"))
}

fn claude_state_file() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home.join(".claude.json"))
}

#[cfg(target_os = "macos")]
fn claude_desktop_support_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home
        .join("Library")
        .join("Application Support")
        .join("Claude"))
}

#[cfg(not(target_os = "macos"))]
fn claude_desktop_support_dir() -> Result<PathBuf> {
    let config = dirs::config_dir().context("Could not find config directory")?;
    Ok(config.join("Claude"))
}

fn desktop_profile_dir(account_id: &str) -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home
        .join(".codex-switcher")
        .join("claude_desktop_profiles")
        .join(account_id))
}

/// Remove stored Claude Desktop profile snapshot files for a deleted account.
pub fn cleanup_desktop_profile(account_id: &str) {
    if let Ok(dir) = desktop_profile_dir(account_id) {
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// Read Claude Desktop's `lastKnownAccountUuid` and auth-related fields from `config.json`.
fn read_desktop_config_auth() -> Result<(Option<String>, Option<Value>)> {
    let dir = claude_desktop_support_dir()?;
    let cfg_path = dir.join("config.json");
    if !cfg_path.exists() {
        return Ok((None, None));
    }
    let content = fs::read_to_string(&cfg_path)?;
    let root: Value = serde_json::from_str(&content)?;
    let Some(obj) = root.as_object() else {
        return Ok((None, None));
    };

    let uuid = obj
        .get("lastKnownAccountUuid")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut fields = serde_json::Map::new();
    for &key in DESKTOP_CONFIG_AUTH_KEYS {
        if let Some(val) = obj.get(key) {
            fields.insert(key.to_string(), val.clone());
        }
    }

    let snapshot = if fields.is_empty() {
        None
    } else {
        Some(Value::Object(fields))
    };

    Ok((uuid, snapshot))
}

/// Snapshot Claude Desktop's `Cookies` database into `~/.codex-switcher/claude_desktop_profiles/<account_id>/Cookies`.
fn snapshot_desktop_cookies(account_id: &str) -> Result<bool> {
    let src_dir = claude_desktop_support_dir()?;
    let src_cookies = src_dir.join("Cookies");
    if !src_cookies.exists() {
        return Ok(false);
    }

    let dst_dir = desktop_profile_dir(account_id)?;
    fs::create_dir_all(&dst_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dst_dir, fs::Permissions::from_mode(0o700));
    }

    let dst_cookies = dst_dir.join("Cookies");
    fs::copy(&src_cookies, &dst_cookies).with_context(|| {
        format!(
            "Failed to snapshot Claude Desktop cookies from {}",
            src_cookies.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dst_cookies, fs::Permissions::from_mode(0o600));
    }

    Ok(true)
}

/// Restore Claude Desktop's `Cookies` database and `config.json` auth fields for `account_id`.
fn restore_desktop_session(
    account_id: &str,
    desktop_config_fields: Option<&Value>,
    has_desktop_cookies: bool,
) -> Result<()> {
    let target_dir = claude_desktop_support_dir()?;
    if !target_dir.exists() {
        return Ok(());
    }

    // 1) Restore Cookies SQLite file (clearing any stale journal/wal/shm files)
    if has_desktop_cookies {
        let src_cookies = desktop_profile_dir(account_id)?.join("Cookies");
        if src_cookies.exists() {
            for sidecar in ["Cookies-journal", "Cookies-wal", "Cookies-shm"] {
                let p = target_dir.join(sidecar);
                if p.exists() {
                    let _ = fs::remove_file(&p);
                }
            }
            let dst_cookies = target_dir.join("Cookies");
            fs::copy(&src_cookies, &dst_cookies).with_context(|| {
                format!(
                    "Failed to restore Claude Desktop cookies to {}",
                    dst_cookies.display()
                )
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&dst_cookies, fs::Permissions::from_mode(0o600));
            }
        }
    }

    // 2) Restore auth-related keys inside ~/Library/Application Support/Claude/config.json
    if let Some(fields) = desktop_config_fields.and_then(|v| v.as_object()) {
        let cfg_path = target_dir.join("config.json");
        if cfg_path.exists() {
            if let Ok(content) = fs::read_to_string(&cfg_path) {
                if let Ok(mut root) = serde_json::from_str::<Value>(&content) {
                    if let Some(obj) = root.as_object_mut() {
                        for &key in DESKTOP_CONFIG_AUTH_KEYS {
                            if let Some(val) = fields.get(key) {
                                obj.insert(key.to_string(), val.clone());
                            } else {
                                obj.remove(key);
                            }
                        }
                        let tmp = cfg_path.with_extension("json.tmp");
                        if fs::write(&tmp, serde_json::to_string_pretty(&root)?).is_ok() {
                            let _ = fs::rename(&tmp, &cfg_path);
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

/// Read live Claude Code CLI OAuth credentials from ~/.claude/.credentials.json and macOS Keychain,
/// returning whichever has the fresher `expiresAt` timestamp.
pub fn read_live_cli_credentials() -> Result<Option<(Value, Option<Value>)>> {
    let file_oauth = read_file_oauth().ok().flatten();
    #[cfg(target_os = "macos")]
    let keychain_oauth = read_keychain_oauth().ok().flatten();
    #[cfg(not(target_os = "macos"))]
    let keychain_oauth: Option<Value> = None;

    let best_oauth = match (file_oauth, keychain_oauth) {
        (Some(f), Some(k)) => {
            let f_exp = f.get("expiresAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let k_exp = k.get("expiresAt").and_then(|v| v.as_i64()).unwrap_or(0);
            if k_exp > f_exp {
                Some(k)
            } else {
                Some(f)
            }
        }
        (Some(f), None) => Some(f),
        (None, Some(k)) => Some(k),
        (None, None) => None,
    };

    let Some(claude_ai_oauth) = best_oauth else {
        return Ok(None);
    };

    let oauth_account = read_claude_json_oauth_account().ok().flatten();
    Ok(Some((claude_ai_oauth, oauth_account)))
}

fn read_file_oauth() -> Result<Option<Value>> {
    let path = claude_credentials_file()?;
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)?;
    let parsed: Value = serde_json::from_str(&content)?;
    Ok(parsed.get("claudeAiOauth").cloned())
}

#[cfg(target_os = "macos")]
fn read_keychain_oauth() -> Result<Option<Value>> {
    let output = Command::new("security")
        .args(["find-generic-password", "-s", CLAUDE_KEYCHAIN_SERVICE, "-w"])
        .output()?;
    if !output.status.success() {
        return Ok(None);
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return Ok(None);
    }
    let parsed: Value = serde_json::from_str(&raw)?;
    Ok(parsed.get("claudeAiOauth").cloned())
}

fn read_claude_json_oauth_account() -> Result<Option<Value>> {
    let path = claude_state_file()?;
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)?;
    let parsed: Value = serde_json::from_str(&content)?;
    Ok(parsed.get("oauthAccount").cloned())
}

/// Write Claude Desktop session and/or Claude Code CLI credentials.
pub fn write_live_credentials(
    account_id: &str,
    claude_ai_oauth: Option<&Value>,
    oauth_account: Option<&Value>,
    desktop_config_fields: Option<&Value>,
    has_desktop_cookies: bool,
) -> Result<()> {
    // 1) Restore Claude Desktop session (Cookies + config.json) if captured
    if has_desktop_cookies || desktop_config_fields.is_some() {
        restore_desktop_session(account_id, desktop_config_fields, has_desktop_cookies)?;
    }

    // 2) Restore Claude Code CLI credentials if this account has them
    if let Some(cli_oauth) = claude_ai_oauth {
        let cred_path = claude_credentials_file()?;
        if let Some(parent) = cred_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file_root = if cred_path.exists() {
            fs::read_to_string(&cred_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(|v| v.is_object())
                .unwrap_or_else(|| json!({}))
        } else {
            json!({})
        };
        if let Some(obj) = file_root.as_object_mut() {
            obj.insert("claudeAiOauth".to_string(), cli_oauth.clone());
        }
        fs::write(&cred_path, serde_json::to_string_pretty(&file_root)?)
            .with_context(|| format!("Failed to write {}", cred_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cred_path, fs::Permissions::from_mode(0o600))?;
        }

        #[cfg(target_os = "macos")]
        {
            let mut kc_root = Command::new("security")
                .args(["find-generic-password", "-s", CLAUDE_KEYCHAIN_SERVICE, "-w"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
                .filter(|v| v.is_object())
                .unwrap_or_else(|| json!({}));
            if let Some(obj) = kc_root.as_object_mut() {
                obj.insert("claudeAiOauth".to_string(), cli_oauth.clone());
            }
            let kc_payload = serde_json::to_string(&kc_root)?;
            let acct = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
            let status = Command::new("security")
                .args([
                    "add-generic-password",
                    "-U",
                    "-s",
                    CLAUDE_KEYCHAIN_SERVICE,
                    "-a",
                    &acct,
                    "-w",
                    &kc_payload,
                ])
                .status()
                .context("Failed to update Claude Keychain entry")?;
            if !status.success() {
                anyhow::bail!("macOS Keychain update for Claude failed");
            }
        }
    }

    if let Some(acct_val) = oauth_account {
        let state_path = claude_state_file()?;
        if state_path.exists() {
            if let Ok(content) = fs::read_to_string(&state_path) {
                if let Ok(mut root) = serde_json::from_str::<Value>(&content) {
                    if let Some(obj) = root.as_object_mut() {
                        obj.insert("oauthAccount".to_string(), acct_val.clone());
                        let tmp = state_path.with_extension("json.tmp");
                        if fs::write(&tmp, serde_json::to_string_pretty(&root)?).is_ok() {
                            let _ = fs::rename(&tmp, &state_path);
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

pub fn extract_email(oauth_account: Option<&Value>) -> Option<String> {
    oauth_account
        .and_then(|v| v.get("emailAddress"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn extract_cli_account_uuid(oauth_account: Option<&Value>) -> Option<String> {
    oauth_account
        .and_then(|v| v.get("accountUuid"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn extract_plan(claude_ai_oauth: Option<&Value>) -> Option<String> {
    claude_ai_oauth?
        .get("subscriptionType")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn import_current_account(name: String) -> Result<ProviderStoredAccount> {
    let (desktop_uuid, desktop_config_fields) = read_desktop_config_auth().unwrap_or((None, None));
    let cli_creds = read_live_cli_credentials().ok().flatten();

    let desktop_cookies_exist = claude_desktop_support_dir()
        .map(|d| d.join("Cookies").exists())
        .unwrap_or(false);

    if !desktop_cookies_exist && cli_creds.is_none() {
        anyhow::bail!(
            "No active Claude Desktop session or Claude Code login found"
        );
    }

    // Only attach Claude Code CLI OAuth credentials if they belong to the same account
    // as Claude Desktop (matching accountUuid), or if Claude Desktop isn't signed in.
    // This prevents inheriting a stale CLI token (and wrong email/plan) when importing
    // a different Claude Desktop account!
    let (claude_ai_oauth, oauth_account) = match (desktop_uuid.as_deref(), cli_creds) {
        (Some(d_uuid), Some((cli_oauth, cli_acct))) => {
            let cli_uuid = extract_cli_account_uuid(cli_acct.as_ref());
            if cli_uuid.as_deref() == Some(d_uuid) {
                (Some(cli_oauth), cli_acct)
            } else {
                (None, None)
            }
        }
        (None, Some((cli_oauth, cli_acct))) => (Some(cli_oauth), cli_acct),
        (_, None) => (None, None),
    };

    let email = extract_email(oauth_account.as_ref()).or_else(|| {
        desktop_uuid
            .as_deref()
            .map(|u| format!("Desktop ({})", &u[..u.len().min(8)]))
    });
    let plan_type = extract_plan(claude_ai_oauth.as_ref())
        .or_else(|| if desktop_cookies_exist { Some("desktop".to_string()) } else { None });

    let mut account = ProviderStoredAccount::new(
        ProviderKind::Claude,
        name,
        email,
        plan_type,
        ProviderCredentials::Claude {
            claude_ai_oauth,
            oauth_account,
            desktop_account_uuid: desktop_uuid,
            desktop_config_fields,
            has_desktop_cookies: false,
        },
    );

    if desktop_cookies_exist {
        let copied = snapshot_desktop_cookies(&account.id)?;
        if let ProviderCredentials::Claude {
            ref mut has_desktop_cookies,
            ..
        } = account.credentials
        {
            *has_desktop_cookies = copied;
        }
    }

    Ok(account)
}

pub fn import_from_file(path: &str, name: String) -> Result<ProviderStoredAccount> {
    let raw = fs::read_to_string(path).with_context(|| format!("Failed to read {path}"))?;
    let parsed: Value =
        serde_json::from_str(raw.trim()).with_context(|| format!("Invalid JSON in {path}"))?;
    let claude_ai_oauth = parsed
        .get("claudeAiOauth")
        .cloned()
        .unwrap_or_else(|| parsed.clone());
    if claude_ai_oauth
        .get("accessToken")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .is_none()
    {
        anyhow::bail!("File does not contain valid Claude OAuth credentials");
    }
    let oauth_account = parsed.get("oauthAccount").cloned();
    let email = extract_email(oauth_account.as_ref());
    let plan_type = extract_plan(Some(&claude_ai_oauth));

    Ok(ProviderStoredAccount::new(
        ProviderKind::Claude,
        name,
        email,
        plan_type,
        ProviderCredentials::Claude {
            claude_ai_oauth: Some(claude_ai_oauth),
            oauth_account,
            desktop_account_uuid: None,
            desktop_config_fields: None,
            has_desktop_cookies: false,
        },
    ))
}

/// Sync any live rotated Claude Desktop cookies / CLI tokens back into the currently active stored account.
pub fn sync_active_account_from_live() {
    let Ok(mut store) = load_provider_accounts(ProviderKind::Claude) else {
        return;
    };
    let Some(active_id) = store.active_account_id.clone() else {
        return;
    };

    let (live_desktop_uuid, live_desktop_cfg) =
        read_desktop_config_auth().unwrap_or((None, None));
    let live_cli = read_live_cli_credentials().ok().flatten();

    if let Some(account) = store.accounts.iter_mut().find(|a| a.id == active_id) {
        if let ProviderCredentials::Claude {
            ref mut claude_ai_oauth,
            ref mut oauth_account,
            ref mut desktop_account_uuid,
            ref mut desktop_config_fields,
            ref mut has_desktop_cookies,
        } = account.credentials
        {
            // Sync Desktop session only if UUID matches (or wasn't recorded yet)
            if desktop_account_uuid.is_none()
                || live_desktop_uuid.is_none()
                || desktop_account_uuid == &live_desktop_uuid
            {
                if let Ok(true) = snapshot_desktop_cookies(&active_id) {
                    *has_desktop_cookies = true;
                }
                if live_desktop_cfg.is_some() {
                    *desktop_config_fields = live_desktop_cfg;
                }
                if desktop_account_uuid.is_none() {
                    *desktop_account_uuid = live_desktop_uuid.clone();
                }
            }

            // Sync CLI credentials only if emails/UUIDs match
            if let Some((live_oauth, live_acct)) = live_cli {
                let stored_uuid = extract_cli_account_uuid(oauth_account.as_ref())
                    .or_else(|| desktop_account_uuid.clone());
                let live_uuid = extract_cli_account_uuid(live_acct.as_ref());
                if stored_uuid.is_none() || live_uuid.is_none() || stored_uuid == live_uuid {
                    *claude_ai_oauth = Some(live_oauth);
                    if live_acct.is_some() {
                        *oauth_account = live_acct;
                    }
                }
            }
        }
        let _ = save_provider_accounts(ProviderKind::Claude, &store);
    }
}

/// Refresh Claude OAuth tokens using the stored refreshToken and persist the updated credentials.
async fn refresh_claude_tokens(account: &ProviderStoredAccount) -> Result<ProviderStoredAccount> {
    let ProviderCredentials::Claude {
        ref claude_ai_oauth,
        ref oauth_account,
        ref desktop_account_uuid,
        ref desktop_config_fields,
        has_desktop_cookies,
    } = account.credentials
    else {
        anyhow::bail!("Invalid credential type for Claude");
    };

    let Some(cli_oauth) = claude_ai_oauth.as_ref() else {
        anyhow::bail!("No Claude Code OAuth token stored for this account");
    };

    let refresh_token = cli_oauth
        .get("refreshToken")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .context("No refreshToken available for Claude account")?;

    let client = reqwest::Client::new();
    let resp = client
        .post(CLAUDE_OAUTH_TOKEN_URL)
        .header("Content-Type", "application/json")
        .header("User-Agent", CLAUDE_USER_AGENT)
        .json(&json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
            "client_id": CLAUDE_OAUTH_CLIENT_ID
        }))
        .send()
        .await
        .context("Failed to send Claude OAuth refresh request")?;

    if !resp.status().is_success() {
        let status = resp.status();
        anyhow::bail!("Claude token refresh failed ({status}). Re-authenticate in Claude Code and re-import.");
    }

    let body: Value = resp.json().await.context("Invalid refresh token response")?;
    let new_access = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .context("Refresh response missing access_token")?;
    let new_refresh = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or(refresh_token);
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);
    let new_expires_at_ms = (Utc::now().timestamp() + expires_in) * 1000;

    let mut updated_oauth = cli_oauth.clone();
    if let Some(obj) = updated_oauth.as_object_mut() {
        obj.insert("accessToken".to_string(), json!(new_access));
        obj.insert("refreshToken".to_string(), json!(new_refresh));
        obj.insert("expiresAt".to_string(), json!(new_expires_at_ms));
    }

    let new_creds = ProviderCredentials::Claude {
        claude_ai_oauth: Some(updated_oauth.clone()),
        oauth_account: oauth_account.clone(),
        desktop_account_uuid: desktop_account_uuid.clone(),
        desktop_config_fields: desktop_config_fields.clone(),
        has_desktop_cookies,
    };
    let updated = update_provider_account_credentials(
        ProviderKind::Claude,
        &account.id,
        new_creds,
        None,
        extract_plan(Some(&updated_oauth)),
    )?;

    if let Ok(store) = load_provider_accounts(ProviderKind::Claude) {
        if store.active_account_id.as_deref() == Some(account.id.as_str()) {
            let _ = write_live_credentials(
                &account.id,
                Some(&updated_oauth),
                oauth_account.as_ref(),
                None,
                false,
            );
        }
    }

    Ok(updated)
}

async fn ensure_fresh_access_token(
    account: &ProviderStoredAccount,
) -> Result<(ProviderStoredAccount, String)> {
    let ProviderCredentials::Claude {
        ref claude_ai_oauth,
        ..
    } = account.credentials
    else {
        anyhow::bail!("Invalid credential type for Claude");
    };

    let Some(cli_oauth) = claude_ai_oauth.as_ref() else {
        anyhow::bail!("Desktop-only session — sign in to Claude Code CLI to check quota or warm up.");
    };

    let expires_at_ms = cli_oauth
        .get("expiresAt")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let now_ms = Utc::now().timestamp_millis();

    let working_account = if expires_at_ms > 0 && now_ms + 60_000 >= expires_at_ms {
        match refresh_claude_tokens(account).await {
            Ok(refreshed) => refreshed,
            Err(_) => account.clone(),
        }
    } else {
        account.clone()
    };

    let ProviderCredentials::Claude {
        ref claude_ai_oauth,
        ..
    } = working_account.credentials
    else {
        anyhow::bail!("Invalid credential type for Claude");
    };
    let token = claude_ai_oauth
        .as_ref()
        .and_then(|v| v.get("accessToken"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .context("Missing Claude accessToken")?
        .to_string();

    Ok((working_account, token))
}

/// Fetch Claude OAuth 5h and 7d quota remaining via `GET /api/oauth/usage`.
pub async fn get_usage(account: &ProviderStoredAccount) -> Result<UsageInfo> {
    let (working_account, access_token) = match ensure_fresh_access_token(account).await {
        Ok(res) => res,
        Err(e) => {
            return Ok(UsageInfo::error(account.id.clone(), e.to_string()));
        }
    };
    let client = reqwest::Client::new();

    let mut resp = send_usage_request(&client, &access_token).await?;
    if resp.status() == StatusCode::UNAUTHORIZED {
        match refresh_claude_tokens(&working_account).await {
            Ok(refreshed) => {
                if let ProviderCredentials::Claude {
                    claude_ai_oauth: Some(ref cli_oauth),
                    ..
                } = refreshed.credentials
                {
                    if let Some(tok) = cli_oauth.get("accessToken").and_then(|v| v.as_str()) {
                        resp = send_usage_request(&client, tok).await?;
                    }
                }
            }
            Err(e) => {
                return Ok(UsageInfo::error(account.id.clone(), e.to_string()));
            }
        }
    }

    let status = resp.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Ok(UsageInfo::error(
            account.id.clone(),
            "Rate limited (429) — try again in a minute.".to_string(),
        ));
    }
    if !status.is_success() {
        return Ok(UsageInfo::error(
            account.id.clone(),
            format!("Claude API error: {status}"),
        ));
    }

    let body: Value = resp
        .json()
        .await
        .context("Failed to parse Claude usage response")?;

    let primary = body.get("five_hour");
    let secondary = body.get("seven_day");

    let parse_reset = |node: Option<&Value>| -> Option<i64> {
        node.and_then(|n| n.get("resets_at"))
            .and_then(|v| v.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp())
    };

    Ok(UsageInfo {
        account_id: account.id.clone(),
        plan_type: working_account.plan_type.clone(),
        primary_used_percent: primary
            .and_then(|n| n.get("utilization"))
            .and_then(|v| v.as_f64()),
        primary_window_minutes: primary.map(|_| 300),
        primary_resets_at: parse_reset(primary),
        secondary_used_percent: secondary
            .and_then(|n| n.get("utilization"))
            .and_then(|v| v.as_f64()),
        secondary_window_minutes: secondary.map(|_| 10080),
        secondary_resets_at: parse_reset(secondary),
        windows: None,
        has_credits: None,
        unlimited_credits: None,
        credits_balance: None,
        error: None,
    })
}

async fn send_usage_request(
    client: &reqwest::Client,
    access_token: &str,
) -> Result<reqwest::Response> {
    client
        .get(CLAUDE_USAGE_URL)
        .header("Authorization", format!("Bearer {access_token}"))
        .header("anthropic-beta", CLAUDE_OAUTH_BETA_HEADER)
        .header("User-Agent", CLAUDE_USER_AGENT)
        .header("Accept", "application/json")
        .send()
        .await
        .context("Failed to fetch Claude usage")
}

/// Send a minimal 1-token request to warm up the Claude account quota window.
pub async fn warmup(account: &ProviderStoredAccount) -> Result<()> {
    let (working_account, access_token) = ensure_fresh_access_token(account).await?;
    let client = reqwest::Client::new();

    let mut resp = send_warmup_request(&client, &access_token).await?;
    if resp.status() == StatusCode::UNAUTHORIZED {
        let refreshed = refresh_claude_tokens(&working_account).await?;
        if let ProviderCredentials::Claude {
            claude_ai_oauth: Some(ref cli_oauth),
            ..
        } = refreshed.credentials
        {
            if let Some(tok) = cli_oauth.get("accessToken").and_then(|v| v.as_str()) {
                resp = send_warmup_request(&client, tok).await?;
            }
        }
    }

    if !resp.status().is_success() {
        let status = resp.status();
        let err_body = resp.text().await.unwrap_or_default();
        println!("[Warmup][Claude] warm-up error ({status}): {err_body}");
        anyhow::bail!("Claude warm-up failed with status {status}");
    }

    Ok(())
}

async fn send_warmup_request(
    client: &reqwest::Client,
    access_token: &str,
) -> Result<reqwest::Response> {
    client
        .post(CLAUDE_MESSAGES_URL)
        .header("Authorization", format!("Bearer {access_token}"))
        .header("anthropic-version", "2023-06-01")
        .header("anthropic-beta", CLAUDE_OAUTH_BETA_HEADER)
        .header("User-Agent", CLAUDE_USER_AGENT)
        .json(&json!({
            "model": "claude-haiku-4-5-20251001",
            "max_tokens": 1,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .context("Failed to send Claude warm-up request")
}

// ============================================================================
// Process detection, close, and reopen
// ============================================================================

pub fn check_processes() -> Result<ProviderProcessInfo> {
    let (pids, background_count) = find_claude_processes()?;
    let count = pids.len();
    Ok(ProviderProcessInfo {
        count,
        background_count,
        can_switch: count == 0,
        pids,
    })
}

pub fn ensure_not_running() -> Result<(), String> {
    let (pids, _) = find_claude_processes().map_err(|e| e.to_string())?;
    if pids.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Cannot switch accounts while {} Claude process{} running",
        pids.len(),
        if pids.len() == 1 { " is" } else { "es are" }
    ))
}

fn find_claude_processes() -> Result<(Vec<u32>, usize)> {
    #[cfg(unix)]
    {
        let output = Command::new("ps")
            .args(["-axo", "pid=,tty=,command="])
            .output()
            .context("Failed to inspect processes")?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut pids = Vec::new();
        let mut bg = 0usize;
        let my_pid = std::process::id();

        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            let Some(pid_str) = parts.next() else { continue };
            let Some(tty) = parts.next() else { continue };
            let cmd = parts.collect::<Vec<_>>().join(" ");
            let Ok(pid) = pid_str.parse::<u32>() else { continue };
            if pid == my_pid {
                continue;
            }
            let lower = cmd.to_ascii_lowercase();
            if lower.contains("codex-switcher") || lower.contains("claude code url handler") {
                continue;
            }

            let is_desktop =
                cmd.contains("/Claude.app/Contents/MacOS/Claude") && !cmd.contains("--type=");
            let first = cmd.split_whitespace().next().unwrap_or("");
            let is_cli = first == "claude" || first.ends_with("/claude");
            let has_tty = tty != "??" && tty != "?";

            if is_desktop || (is_cli && has_tty) {
                pids.push(pid);
            } else if is_cli {
                bg += 1;
            }
        }
        pids.sort_unstable();
        pids.dedup();
        Ok((pids, bg))
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let output = Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .context("Failed to inspect Windows processes")?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut pids = Vec::new();
        let my_pid = std::process::id();

        for line in stdout.lines() {
            let cols: Vec<&str> = line.split("\",\"").collect();
            if cols.len() < 2 {
                continue;
            }
            let image = cols[0].trim_matches('"').to_ascii_lowercase();
            let pid_str = cols[1].trim_matches('"');
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            if pid == my_pid {
                continue;
            }
            if image == "claude.exe" {
                pids.push(pid);
            }
        }
        pids.sort_unstable();
        pids.dedup();
        Ok((pids, 0))
    }

    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        Ok((Vec::new(), 0))
    }
}

pub fn kill_processes(force_close: bool) -> Result<KillProviderProcessesResult> {
    let (pids, _) = find_claude_processes()?;
    let targeted_count = pids.len();

    #[cfg(target_os = "macos")]
    {
        if !force_close && !pids.is_empty() {
            let _ = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    r#"tell application id "com.anthropic.claudefordesktop" to quit"#,
                ])
                .status();
            wait_for_exit(&pids, Duration::from_secs(5));
        }

        let signal = if force_close { "-9" } else { "-TERM" };
        for &pid in &pids {
            if process_exists(pid) {
                let _ = Command::new("/bin/kill")
                    .args([signal, &pid.to_string()])
                    .status();
            }
        }
        wait_for_exit(&pids, Duration::from_secs(3));

        let killed_pids: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| !process_exists(*pid))
            .collect();
        let failed_pids: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| process_exists(*pid))
            .collect();

        Ok(KillProviderProcessesResult {
            targeted_count,
            killed_pids,
            failed_pids,
        })
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        for &pid in &pids {
            let mut args = vec!["/PID", &pid.to_string()];
            if force_close {
                args.insert(0, "/F");
                args.insert(1, "/T");
            }
            let _ = Command::new("taskkill")
                .args(&args)
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        std::thread::sleep(Duration::from_millis(800));
        let (remaining, _) = find_claude_processes().unwrap_or_default();
        let killed_pids: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| !remaining.contains(pid))
            .collect();
        let failed_pids: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| remaining.contains(pid))
            .collect();

        Ok(KillProviderProcessesResult {
            targeted_count,
            killed_pids,
            failed_pids,
        })
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Ok(KillProviderProcessesResult {
            targeted_count,
            killed_pids: Vec::new(),
            failed_pids: pids,
        })
    }
}

pub fn open_app() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        if Command::new("open")
            .args(["-b", "com.anthropic.claudefordesktop"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        if Command::new("open")
            .args(["-a", "Claude"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        anyhow::bail!("Claude app is not installed or could not be opened");
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let candidates = [
            PathBuf::from(&local_app)
                .join("AnthropicClaude")
                .join("claude.exe"),
            PathBuf::from(&local_app)
                .join("Programs")
                .join("claude-desktop")
                .join("Claude.exe"),
        ];
        for exe in candidates {
            if exe.exists() {
                Command::new(&exe)
                    .spawn()
                    .with_context(|| format!("Failed to launch {}", exe.display()))?;
                return Ok(());
            }
        }
        let status = Command::new("cmd")
            .args(["/C", "start", "", "Claude"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .context("Failed to launch Claude on Windows")?;
        if status.success() {
            return Ok(());
        }
        anyhow::bail!("Claude app is not installed or could not be opened");
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        anyhow::bail!("Opening Claude is currently supported on macOS and Windows");
    }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .map(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .any(|v| v == pid.to_string())
        })
        .unwrap_or(false)
}

#[cfg(unix)]
fn wait_for_exit(pids: &[u32], timeout: Duration) {
    let start = Instant::now();
    while pids.iter().any(|&p| process_exists(p)) && start.elapsed() < timeout {
        std::thread::sleep(Duration::from_millis(120));
    }
}
