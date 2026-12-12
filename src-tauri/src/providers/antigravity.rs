//! Antigravity auth token swapping, process control, quota & warmup

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use base64::Engine;
use chrono::DateTime;
use reqwest::StatusCode;
use serde_json::{json, Value};

use crate::providers::storage::{
    load_provider_accounts, save_provider_accounts, update_provider_account_plan,
};
use crate::providers::types::{
    KillProviderProcessesResult, ProviderCredentials, ProviderKind, ProviderProcessInfo,
    ProviderStoredAccount,
};
use crate::types::{UsageInfo, UsageWindow};

const GO_KEYRING_BASE64_PREFIX: &str = "go-keyring-base64:";
const CLOUDCODE_BASE_URL: &str = "https://cloudcode-pa.googleapis.com";
const ANTIGRAVITY_USER_AGENT: &str = "antigravity/1.0";

fn jetski_token_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home.join(".gemini").join("jetski-standalone-oauth-token"))
}

#[cfg(target_os = "macos")]
fn antigravity_app_storage_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home
        .join("Library")
        .join("Application Support")
        .join("Antigravity")
        .join("app_storage.json"))
}

/// Read the active Antigravity OAuth JSON payload from Keychain (macOS) or standalone token file.
pub fn read_live_payload() -> Result<Option<Value>> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(Some(payload)) = read_macos_keychain_payload() {
            return Ok(Some(payload));
        }
    }

    let path = jetski_token_path()?;
    if !path.exists() {
        return Ok(None);
    }

    let raw = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let parsed: Value = serde_json::from_str(raw.trim())
        .with_context(|| format!("Failed to parse {}", path.display()))?;
    Ok(Some(parsed))
}

#[cfg(target_os = "macos")]
const ANTIGRAVITY_KEYCHAIN_ACCOUNTS: &[&str] = &["antigravity-unified", "antigravity"];

fn extract_token_expiry(payload: &Value) -> Option<i64> {
    payload
        .get("token")
        .and_then(|t| t.get("expiry"))
        .and_then(|v| v.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
}

#[cfg(target_os = "macos")]
fn read_macos_keychain_entry(account: &str) -> Result<Option<Value>> {
    let output = Command::new("security")
        .args([
            "find-generic-password",
            "-s",
            "gemini",
            "-a",
            account,
            "-w",
        ])
        .output()
        .context("Failed to run macOS security CLI")?;

    if !output.status.success() {
        return Ok(None);
    }

    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return Ok(None);
    }

    let json_str = if let Some(b64) = raw.strip_prefix(GO_KEYRING_BASE64_PREFIX) {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .context("Failed to base64-decode Antigravity keychain entry")?;
        String::from_utf8(bytes).context("Antigravity keychain entry is not valid UTF-8")?
    } else {
        raw
    };

    let parsed: Value = serde_json::from_str(&json_str)
        .context("Failed to parse Antigravity keychain JSON")?;
    Ok(Some(parsed))
}

#[cfg(target_os = "macos")]
fn read_macos_keychain_payload() -> Result<Option<Value>> {
    let mut best: Option<(Value, i64)> = None;

    for &account in ANTIGRAVITY_KEYCHAIN_ACCOUNTS {
        if let Ok(Some(payload)) = read_macos_keychain_entry(account) {
            if extract_access_token(&payload).is_none() {
                continue;
            }
            let exp = extract_token_expiry(&payload).unwrap_or(i64::MIN);
            match &best {
                None => best = Some((payload, exp)),
                Some((_, best_exp)) if exp > *best_exp => best = Some((payload, exp)),
                _ => {}
            }
        }
    }

    Ok(best.map(|(p, _)| p))
}

#[cfg(target_os = "macos")]
fn write_macos_keychain_entry(account: &str, payload: &Value) -> Result<()> {
    let serialized =
        serde_json::to_string(payload).context("Failed to serialize Antigravity token payload")?;
    let encoded = format!(
        "{GO_KEYRING_BASE64_PREFIX}{}",
        base64::engine::general_purpose::STANDARD.encode(serialized.as_bytes())
    );
    let status = Command::new("security")
        .args([
            "add-generic-password",
            "-U",
            "-s",
            "gemini",
            "-a",
            account,
            "-w",
            &encoded,
        ])
        .status()
        .with_context(|| format!("Failed to update Antigravity macOS Keychain entry ({account})"))?;
    if !status.success() {
        anyhow::bail!("macOS Keychain update for Antigravity ({account}) failed");
    }
    Ok(())
}

/// Write an Antigravity OAuth payload into Keychain (macOS), standalone token file, and app_storage.json.
pub fn write_live_payload(payload: &Value) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        // Write to both "antigravity-unified" (newer Antigravity builds) and legacy "antigravity"
        let mut unified_payload = payload.clone();
        if let Some(obj) = unified_payload.as_object_mut() {
            obj.insert("unified".to_string(), Value::Bool(true));
        }
        write_macos_keychain_entry("antigravity-unified", &unified_payload)?;
        write_macos_keychain_entry("antigravity", payload)?;
    }

    let path = jetski_token_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let pretty = serde_json::to_string_pretty(payload)?;
    fs::write(&path, pretty)
        .with_context(|| format!("Failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }

    #[cfg(target_os = "macos")]
    if let Some(email) = extract_email(payload) {
        let _ = update_app_storage_email(&email);
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn update_app_storage_email(email: &str) -> Result<()> {
    let path = antigravity_app_storage_path()?;
    if !path.exists() {
        return Ok(());
    }
    let content = fs::read_to_string(&path)?;
    let mut json: Value = serde_json::from_str(&content)?;
    if let Some(obj) = json.as_object_mut() {
        obj.insert(
            "jetski.onboarding.lastLoginUsername".to_string(),
            Value::String(email.to_string()),
        );
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&json)?)?;
        fs::rename(&tmp, &path)?;
    }
    Ok(())
}

pub fn extract_email(payload: &Value) -> Option<String> {
    payload
        .get("id_token_email")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            #[cfg(target_os = "macos")]
            {
                let path = antigravity_app_storage_path().ok()?;
                let content = fs::read_to_string(path).ok()?;
                let v: Value = serde_json::from_str(&content).ok()?;
                v.get("jetski.onboarding.lastLoginUsername")
                    .and_then(|u| u.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            }
            #[cfg(not(target_os = "macos"))]
            {
                None
            }
        })
}

pub fn extract_access_token(payload: &Value) -> Option<&str> {
    payload
        .get("token")
        .and_then(|t| t.get("access_token"))
        .and_then(|v| v.as_str())
        .or_else(|| payload.get("access_token").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
}

/// Snapshot the currently active Antigravity session into a new StoredAccount.
pub fn import_current_account(name: String) -> Result<ProviderStoredAccount> {
    let payload = read_live_payload()?
        .context("No active Antigravity login found in Keychain or ~/.gemini/jetski-standalone-oauth-token")?;
    if extract_access_token(&payload).is_none() {
        anyhow::bail!("Active Antigravity credentials do not contain an access_token");
    }
    let email = extract_email(&payload);

    Ok(ProviderStoredAccount::new(
        ProviderKind::Antigravity,
        name,
        email,
        None,
        ProviderCredentials::Antigravity { payload },
    ))
}

/// Import an Antigravity account from a JSON token file.
pub fn import_from_file(path: &str, name: String) -> Result<ProviderStoredAccount> {
    let raw = fs::read_to_string(path).with_context(|| format!("Failed to read {path}"))?;
    let payload: Value =
        serde_json::from_str(raw.trim()).with_context(|| format!("Invalid JSON in {path}"))?;
    if extract_access_token(&payload).is_none() {
        anyhow::bail!("JSON file does not contain a valid Antigravity access_token");
    }
    let email = payload
        .get("id_token_email")
        .and_then(|v| v.as_str())
        .map(String::from);

    Ok(ProviderStoredAccount::new(
        ProviderKind::Antigravity,
        name,
        email,
        None,
        ProviderCredentials::Antigravity { payload },
    ))
}

/// Sync any live refreshed tokens back to the currently active stored account before switching away.
pub fn sync_active_account_from_live() {
    let Ok(mut store) = load_provider_accounts(ProviderKind::Antigravity) else {
        return;
    };
    let Some(active_id) = store.active_account_id.clone() else {
        return;
    };
    let Ok(Some(live_payload)) = read_live_payload() else {
        return;
    };
    let live_email = live_payload
        .get("id_token_email")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase());

    if let Some(account) = store.accounts.iter_mut().find(|a| a.id == active_id) {
        let stored_email = account.email.as_deref().map(|s| s.to_ascii_lowercase());
        // Only sync if emails match (or stored email is unknown) so we never clobber another account.
        if stored_email.is_none() || live_email.is_none() || stored_email == live_email {
            account.credentials = ProviderCredentials::Antigravity {
                payload: live_payload,
            };
            let _ = save_provider_accounts(ProviderKind::Antigravity, &store);
        }
    }
}

/// If the live Antigravity Keychain/token file currently belongs to `account` and has a fresher
/// access token, persist it to `antigravity_accounts.json` and return the refreshed account.
fn sync_account_with_live_if_matching(account: &ProviderStoredAccount) -> ProviderStoredAccount {
    let Ok(Some(live_payload)) = read_live_payload() else {
        return account.clone();
    };
    let Some(live_email) = live_payload
        .get("id_token_email")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return account.clone();
    };
    let Some(stored_email) = account
        .email
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return account.clone();
    };
    if live_email != stored_email {
        return account.clone();
    }

    let ProviderCredentials::Antigravity {
        payload: ref stored_payload,
    } = account.credentials
    else {
        return account.clone();
    };

    let live_token = extract_access_token(&live_payload);
    let stored_token = extract_access_token(stored_payload);
    if live_token.is_none() || live_token == stored_token {
        return account.clone();
    }

    let live_exp = extract_token_expiry(&live_payload);
    let stored_exp = extract_token_expiry(stored_payload);
    if let (Some(l), Some(s)) = (live_exp, stored_exp) {
        if l < s {
            return account.clone();
        }
    }

    if let Ok(mut store) = load_provider_accounts(ProviderKind::Antigravity) {
        if let Some(entry) = store.accounts.iter_mut().find(|a| a.id == account.id) {
            entry.credentials = ProviderCredentials::Antigravity {
                payload: live_payload.clone(),
            };
            let _ = save_provider_accounts(ProviderKind::Antigravity, &store);
        }
    }

    let mut updated = account.clone();
    updated.credentials = ProviderCredentials::Antigravity {
        payload: live_payload,
    };
    updated
}

/// Fetch Antigravity quota remaining via Cloud Code Assist internal API.
pub async fn get_usage(account: &ProviderStoredAccount) -> Result<UsageInfo> {
    let account = sync_account_with_live_if_matching(account);
    let ProviderCredentials::Antigravity { ref payload } = account.credentials else {
        anyhow::bail!("Invalid credential type for Antigravity");
    };
    let Some(access_token) = extract_access_token(payload) else {
        return Ok(UsageInfo::error(
            account.id.clone(),
            "Missing Antigravity access token".to_string(),
        ));
    };

    let client = reqwest::Client::new();

    // 1) Fetch plan/tier info via loadCodeAssist (best-effort)
    let mut detected_plan = account
        .plan_type
        .clone()
        .filter(|p| !p.eq_ignore_ascii_case("consumer"));
    if let Ok(resp) = client
        .post(format!("{CLOUDCODE_BASE_URL}/v1internal:loadCodeAssist"))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("User-Agent", ANTIGRAVITY_USER_AGENT)
        .json(&json!({
            "metadata": {
                "ideType": "IDE_UNSPECIFIED",
                "platform": "PLATFORM_UNSPECIFIED",
                "pluginType": "GEMINI"
            }
        }))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<Value>().await {
                let tier = body
                    .get("paidTier")
                    .and_then(|t| t.get("name"))
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        body.get("currentTier")
                            .and_then(|t| t.get("name"))
                            .and_then(|v| v.as_str())
                    })
                    .or_else(|| {
                        body.get("currentTier")
                            .and_then(|t| t.get("id"))
                            .and_then(|v| v.as_str())
                    });
                if let Some(t) = tier {
                    let normalized = normalize_antigravity_tier(t);
                    detected_plan = Some(normalized.clone());
                    let _ = update_provider_account_plan(
                        ProviderKind::Antigravity,
                        &account.id,
                        normalized,
                    );
                }
            }
        }
    }

    // 2) Fetch model quotas via fetchAvailableModels
    let resp = client
        .post(format!(
            "{CLOUDCODE_BASE_URL}/v1internal:fetchAvailableModels"
        ))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("User-Agent", ANTIGRAVITY_USER_AGENT)
        .json(&json!({}))
        .send()
        .await
        .context("Failed to contact Antigravity quota API")?;

    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED {
        return Ok(UsageInfo::error(
            account.id.clone(),
            "Access token expired (401). Switch to this account, open Antigravity to refresh, then click refresh."
                .to_string(),
        ));
    }
    if !status.is_success() {
        return Ok(UsageInfo::error(
            account.id.clone(),
            format!("Antigravity API error: {status}"),
        ));
    }

    let body: Value = resp
        .json()
        .await
        .context("Failed to parse Antigravity quota response")?;

    let (gemini_used, gemini_reset, partner_used, partner_reset) = parse_model_quotas(&body);
    let mut windows: Vec<UsageWindow> = Vec::new();

    // 3) Fetch weekly + 5h summary buckets (Gemini + Claude & GPT) via retrieveUserQuotaSummary
    if let Ok(summary_resp) = client
        .post(format!(
            "{CLOUDCODE_BASE_URL}/v1internal:retrieveUserQuotaSummary"
        ))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("User-Agent", ANTIGRAVITY_USER_AGENT)
        .json(&json!({}))
        .send()
        .await
    {
        if summary_resp.status().is_success() {
            if let Ok(summary_body) = summary_resp.json::<Value>().await {
                windows = parse_summary_quota_windows(
                    &summary_body,
                    detected_plan.as_deref(),
                    partner_used.is_some(),
                );
            }
        }
    }

    let primary = windows
        .iter()
        .find(|w| w.id.starts_with("gemini"))
        .or_else(|| windows.first());
    let secondary = windows
        .iter()
        .find(|w| w.id.starts_with("3p") || w.id.starts_with("partner"));

    let final_primary_used = primary.map(|w| w.used_percent).or(gemini_used);
    let final_primary_window = primary
        .and_then(|w| w.window_minutes)
        .or_else(|| gemini_used.map(|_| 300));
    let final_primary_reset = primary.and_then(|w| w.resets_at).or(gemini_reset);

    let is_free = detected_plan
        .as_deref()
        .map(|p| p.eq_ignore_ascii_case("free"))
        .unwrap_or(false);
    let final_secondary_used = if is_free && secondary.is_none() {
        None
    } else {
        secondary.map(|w| w.used_percent).or(partner_used)
    };
    let final_secondary_window = if final_secondary_used.is_some() {
        secondary.and_then(|w| w.window_minutes).or(Some(300))
    } else {
        None
    };
    let final_secondary_reset = if final_secondary_used.is_some() {
        secondary.and_then(|w| w.resets_at).or(partner_reset)
    } else {
        None
    };

    Ok(UsageInfo {
        account_id: account.id.clone(),
        plan_type: detected_plan,
        primary_used_percent: final_primary_used,
        primary_window_minutes: final_primary_window,
        primary_resets_at: final_primary_reset,
        secondary_used_percent: final_secondary_used,
        secondary_window_minutes: final_secondary_window,
        secondary_resets_at: final_secondary_reset,
        windows: if windows.is_empty() {
            None
        } else {
            Some(windows)
        },
        has_credits: None,
        unlimited_credits: None,
        credits_balance: None,
        error: None,
    })
}

fn parse_summary_quota_windows(
    body: &Value,
    plan_type: Option<&str>,
    has_partner_models: bool,
) -> Vec<UsageWindow> {
    let Some(groups) = body.get("groups").and_then(|g| g.as_array()) else {
        return Vec::new();
    };
    let is_free = plan_type
        .map(|p| p.eq_ignore_ascii_case("free"))
        .unwrap_or(false);

    let mut ranked: Vec<(u8, UsageWindow)> = Vec::new();
    for group in groups {
        let display = group
            .get("displayName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_partner =
            display.contains("claude") || display.contains("gpt") || display.contains("3p");
        if is_free && is_partner && !has_partner_models {
            continue;
        }
        let Some(buckets) = group.get("buckets").and_then(|b| b.as_array()) else {
            continue;
        };
        for bucket in buckets {
            let Some(rem) = bucket.get("remainingFraction").and_then(|v| v.as_f64()) else {
                continue;
            };
            let rem_clamped = rem.clamp(0.0, 1.0);
            let used_percent = ((1.0 - rem_clamped) * 100.0).round();
            let bucket_id = bucket
                .get("bucketId")
                .and_then(|id| id.as_str())
                .unwrap_or("");
            let window_label = bucket
                .get("window")
                .and_then(|w| w.as_str())
                .or_else(|| bucket.get("refreshWindowLabel").and_then(|w| w.as_str()))
                .unwrap_or("");
            let is_weekly = window_label.eq_ignore_ascii_case("weekly")
                || bucket_id.to_ascii_lowercase().contains("weekly");
            if is_free && !is_weekly {
                continue;
            }
            let has_description = bucket
                .get("description")
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let resets_at = if rem_clamped >= 0.9999 && !has_description {
                None
            } else {
                bucket
                    .get("resetTime")
                    .and_then(|v| v.as_str())
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.timestamp())
            };
            let (rank, id, label, window_minutes) = match (is_partner, is_weekly) {
                (false, true) => (
                    0u8,
                    if bucket_id.is_empty() {
                        "gemini-weekly".to_string()
                    } else {
                        bucket_id.to_string()
                    },
                    "Gemini (Weekly)".to_string(),
                    Some(10080),
                ),
                (false, false) => (
                    1u8,
                    if bucket_id.is_empty() {
                        "gemini-5h".to_string()
                    } else {
                        bucket_id.to_string()
                    },
                    "Gemini (5h)".to_string(),
                    Some(300),
                ),
                (true, true) => (
                    2u8,
                    if bucket_id.is_empty() {
                        "3p-weekly".to_string()
                    } else {
                        bucket_id.to_string()
                    },
                    "Claude & GPT (Weekly)".to_string(),
                    Some(10080),
                ),
                (true, false) => (
                    3u8,
                    if bucket_id.is_empty() {
                        "3p-5h".to_string()
                    } else {
                        bucket_id.to_string()
                    },
                    "Claude & GPT (5h)".to_string(),
                    Some(300),
                ),
            };
            ranked.push((
                rank,
                UsageWindow {
                    id,
                    label,
                    used_percent,
                    window_minutes,
                    resets_at,
                },
            ));
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, w)| w).collect()
}

fn normalize_antigravity_tier(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("ultra") {
        "ultra".to_string()
    } else if lower.contains("pro") {
        "pro".to_string()
    } else if lower.contains("enterprise") {
        "enterprise".to_string()
    } else if lower.contains("standard") || lower.contains("plus") {
        "standard".to_string()
    } else if lower.contains("free") || lower.contains("starter") {
        "free".to_string()
    } else {
        raw.to_string()
    }
}

fn parse_model_quotas(body: &Value) -> (Option<f64>, Option<i64>, Option<f64>, Option<i64>) {
    let Some(models) = body.get("models").and_then(|m| m.as_object()) else {
        return (None, None, None, None);
    };

    let mut gemini_min_remaining: Option<f64> = None;
    let mut gemini_reset: Option<i64> = None;
    let mut partner_min_remaining: Option<f64> = None;
    let mut partner_reset: Option<i64> = None;

    for (model_id, info) in models {
        let Some(quota) = info.get("quotaInfo") else {
            continue;
        };
        let Some(remaining) = quota.get("remainingFraction").and_then(|v| v.as_f64()) else {
            continue;
        };
        let reset_ts = quota
            .get("resetTime")
            .and_then(|v| v.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp());

        let lower = model_id.to_ascii_lowercase();
        let is_partner = lower.contains("claude") || lower.contains("gpt") || lower.contains("oss");
        if is_partner {
            if partner_min_remaining.is_none_or(|cur| remaining < cur) {
                partner_min_remaining = Some(remaining);
                partner_reset = reset_ts;
            }
        } else if gemini_min_remaining.is_none_or(|cur| remaining < cur) {
            gemini_min_remaining = Some(remaining);
            gemini_reset = reset_ts;
        }
    }

    let to_used = |rem: Option<f64>| rem.map(|r| ((1.0 - r.clamp(0.0, 1.0)) * 100.0).round());
    (
        to_used(gemini_min_remaining),
        gemini_reset,
        to_used(partner_min_remaining),
        partner_reset,
    )
}

fn collect_cloudcode_warmup_models(body: &Value) -> Vec<String> {
    let mut ranked: Vec<(u8, String)> = Vec::new();
    if let Some(models) = body.get("models").and_then(|m| m.as_object()) {
        for model_id in models.keys() {
            let lower = model_id.to_ascii_lowercase();
            if !lower.contains("gemini")
                || lower.contains("image")
                || lower.contains("nano")
                || lower.contains("tts")
                || lower.contains("audio")
                || lower.contains("embed")
            {
                continue;
            }
            let prio = if lower.contains("flash-lite") || lower.contains("flash_lite") {
                0u8
            } else if lower.contains("flash") {
                1u8
            } else {
                2u8
            };
            ranked.push((prio, model_id.clone()));
        }
    }
    ranked.sort_by_key(|(p, _)| *p);
    let mut out: Vec<String> = ranked.into_iter().map(|(_, m)| m).collect();
    for fallback in ["gemini-2.5-flash", "gemini-2.5-flash-lite"] {
        if !out.iter().any(|m| m == fallback) {
            out.push(fallback.to_string());
        }
    }
    out
}

/// Send a minimal warmup request for an Antigravity account.
pub async fn warmup(account: &ProviderStoredAccount) -> Result<()> {
    let account = sync_account_with_live_if_matching(account);
    let ProviderCredentials::Antigravity { ref payload } = account.credentials else {
        anyhow::bail!("Invalid credential type for Antigravity");
    };
    let access_token = extract_access_token(payload)
        .context("Missing Antigravity access token")?;

    let client = reqwest::Client::new();

    // Call loadCodeAssist to obtain project id and validate session
    let load_resp = client
        .post(format!("{CLOUDCODE_BASE_URL}/v1internal:loadCodeAssist"))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("User-Agent", ANTIGRAVITY_USER_AGENT)
        .json(&json!({
            "metadata": {
                "ideType": "IDE_UNSPECIFIED",
                "platform": "PLATFORM_UNSPECIFIED",
                "pluginType": "GEMINI"
            }
        }))
        .send()
        .await
        .context("Failed to send Antigravity loadCodeAssist request")?;

    if load_resp.status() == StatusCode::UNAUTHORIZED {
        anyhow::bail!("Access token expired (401). Open Antigravity to refresh token.");
    }
    if !load_resp.status().is_success() {
        anyhow::bail!("Antigravity loadCodeAssist failed with {}", load_resp.status());
    }

    let load_body: Value = load_resp.json().await.unwrap_or_else(|_| json!({}));
    let Some(project) = load_body
        .get("cloudaicompanionProject")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        anyhow::bail!(
            "Warm-up unavailable for this Antigravity OAuth client on cloudcode-pa (no project ID returned)"
        );
    };

    let models_body = match client
        .post(format!("{CLOUDCODE_BASE_URL}/v1internal:fetchAvailableModels"))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("User-Agent", ANTIGRAVITY_USER_AGENT)
        .json(&json!({}))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or_else(|_| json!({})),
        _ => json!({}),
    };
    let candidates = collect_cloudcode_warmup_models(&models_body);

    let mut last_err = String::from("Antigravity warm-up failed");
    let mut saw_429 = false;
    for model_id in candidates {
        let gen_resp = client
            .post(format!("{CLOUDCODE_BASE_URL}/v1internal:generateContent"))
            .header("Authorization", format!("Bearer {access_token}"))
            .header("User-Agent", ANTIGRAVITY_USER_AGENT)
            .json(&json!({
                "model": model_id,
                "project": project,
                "request": {
                    "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
                    "generationConfig": {"maxOutputTokens": 1}
                }
            }))
            .send()
            .await
            .context("Failed to send Antigravity warm-up request")?;

        let status = gen_resp.status();
        if status.is_success() {
            println!("[Warmup][Antigravity] generateContent succeeded with {model_id}");
            return Ok(());
        }
        let err_body = gen_resp.text().await.unwrap_or_default();
        println!("[Warmup][Antigravity] {model_id} status {status}: {err_body}");
        if status == StatusCode::TOO_MANY_REQUESTS {
            saw_429 = true;
            last_err = format!("Gemini quota exhausted (429) on {model_id}");
        } else {
            last_err = format!("Antigravity warm-up failed with status {status} on {model_id}");
        }
    }

    if saw_429 {
        anyhow::bail!("Gemini quota exhausted (429) — wait for reset");
    }
    anyhow::bail!("{last_err}")
}

// ============================================================================
// Process detection, close, and reopen
// ============================================================================

pub fn check_processes() -> Result<ProviderProcessInfo> {
    let (pids, background_count) = find_antigravity_processes()?;
    let count = pids.len();
    Ok(ProviderProcessInfo {
        count,
        background_count,
        can_switch: count == 0,
        pids,
    })
}

pub fn ensure_not_running() -> Result<(), String> {
    let (pids, _) = find_antigravity_processes().map_err(|e| e.to_string())?;
    if pids.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Cannot switch accounts while {} Antigravity process{} running",
        pids.len(),
        if pids.len() == 1 { " is" } else { "es are" }
    ))
}

fn find_antigravity_processes() -> Result<(Vec<u32>, usize)> {
    #[cfg(unix)]
    {
        let output = Command::new("ps")
            .args(["-axo", "pid=,command="])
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
            let mut parts = trimmed.splitn(2, char::is_whitespace);
            let Some(pid_str) = parts.next() else { continue };
            let Some(cmd) = parts.next().map(str::trim) else { continue };
            let Ok(pid) = pid_str.parse::<u32>() else { continue };
            if pid == my_pid {
                continue;
            }
            if cmd.to_ascii_lowercase().contains("codex-switcher") {
                continue;
            }

            if cmd.contains("/Antigravity.app/Contents/MacOS/Antigravity")
                && !cmd.contains("--type=")
            {
                pids.push(pid);
            } else if cmd.contains("/Antigravity.app/Contents/Resources/bin/language_server") {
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
            if image == "antigravity.exe" {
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
    let (pids, _) = find_antigravity_processes()?;
    let targeted_count = pids.len();

    #[cfg(target_os = "macos")]
    {
        if !force_close && !pids.is_empty() {
            let _ = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    r#"tell application id "com.google.antigravity" to quit"#,
                ])
                .status();
            wait_for_exit(&pids, Duration::from_secs(6));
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
        let (remaining, _) = find_antigravity_processes().unwrap_or_default();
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
            .args(["-b", "com.google.antigravity"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        if Command::new("open")
            .args(["-a", "Antigravity"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        anyhow::bail!("Antigravity app is not installed or could not be opened");
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let candidates = [
            PathBuf::from(&local_app)
                .join("Programs")
                .join("Antigravity")
                .join("Antigravity.exe"),
            PathBuf::from(&local_app)
                .join("Antigravity")
                .join("Antigravity.exe"),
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
            .args(["/C", "start", "", "Antigravity"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .context("Failed to launch Antigravity on Windows")?;
        if status.success() {
            return Ok(());
        }
        anyhow::bail!("Antigravity app is not installed or could not be opened");
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        anyhow::bail!("Opening Antigravity is currently supported on macOS and Windows");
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
