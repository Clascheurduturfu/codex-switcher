# Claude & Antigravity Integration Guide

This document summarizes the multi-provider (`Codex | Antigravity | Claude`) integration added to this fork of `codex-switcher`, what is already implemented, and the remaining backend work for Antigravity's newer `antigravity-unified` OAuth tokens.

## 1. Architecture Overview

### Backend (`src-tauri/src/`)
- `providers/types.rs` — Shared types (`ProviderKind`, `ProviderStoredAccount`, `ProviderCredentials`, `ProviderAccountInfo`, `ProviderProcessInfo`, `KillProviderProcessesResult`).
- `providers/storage.rs` — Persists saved accounts in `~/.codex-switcher/antigravity_accounts.json` and `~/.codex-switcher/claude_accounts.json` (`0600` on Unix), plus `update_provider_account_plan(...)`.
- `providers/antigravity.rs` — Antigravity auth swap, process detection/close/reopen (macOS + Windows), quota fetching, and warm-up.
- `providers/claude.rs` — Claude Code auth swap (macOS Keychain `Claude Code-credentials` / `~/.claude/.credentials.json` + `~/.claude.json` `oauthAccount`), process detection/close/reopen (macOS + Windows), OAuth refresh, quota fetching, and warm-up.
- `commands/provider.rs` — Tauri commands exposed to the frontend:
  - `provider_list_accounts`, `provider_import_current`, `provider_import_file`, `provider_switch_account`, `provider_delete_account`, `provider_rename_account`
  - `provider_get_usage`, `provider_warmup_account`, `provider_warmup_all_accounts`
  - `provider_check_processes`, `provider_kill_processes`, `provider_open_app`
- `types.rs` — `UsageWindow` (`id`, `label`, `used_percent`, `window_minutes`, `resets_at`) and `windows: Option<Vec<UsageWindow>>` on `UsageInfo`.

### Frontend (`src/`)
- `types/index.ts` — `UsageWindow`, `UsageInfo.windows`, `ExternalProvider`, `ProviderTab`, `ProviderAccountInfo`, `ProviderAccountWithUsage`.
- `hooks/useProviderAccounts.ts` — Manages provider accounts, usage refresh, process polling, and automatic post-warmup usage refresh (`warmupAccount` & `warmupAllAccounts`).
- `components/ProviderTabView.tsx` & `components/AddProviderAccountModal.tsx` — UI matching the Codex tab (account cards, eye mask toggle, refresh, warm-up bolt, close/open app controls, current-session & file import).
- `components/UsageBar.tsx` — Renders `usage.windows` when present (falling back to `primary_*` / `secondary_*`) and formats multi-day countdowns (`Xd Yh`).
- `TrayMenu.tsx` — 3-tab tray switcher (`Codex | Antigravity | Claude`) with multi-window bar rendering and live `plan_type` badge sync.

## 2. Antigravity Auth Storage & Process Control

- **macOS Keychain**: Antigravity stores OAuth payloads in service `"gemini"` under two account names (`"antigravity-unified"` for newer builds and `"antigravity"` for legacy builds), prefixed with `go-keyring-base64:` followed by base64-encoded JSON.
- **Standalone file**: `~/.gemini/jetski-standalone-oauth-token` (JSON, `0600`).
- **App metadata (macOS)**: `~/Library/Application Support/Antigravity/app_storage.json` (`jetski.onboarding.lastLoginUsername`).
- **Switching**: `write_live_payload()` updates both Keychain entries, writes `jetski-standalone-oauth-token`, and updates `app_storage.json`. `sync_active_account_from_live()` and `sync_account_with_live_if_matching()` preserve fresher tokens when Antigravity refreshes them.
- **Process control**:
  - macOS: detects `/Antigravity.app/Contents/MacOS/Antigravity` (excluding `--type=` helpers); quits via AppleScript (`com.google.antigravity`) or `kill`, reopens via `open -b com.google.antigravity`.
  - Windows: detects `antigravity.exe` via `tasklist`, closes via `taskkill`, reopens from `%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe` or `%LOCALAPPDATA%\Antigravity\Antigravity.exe`.

## 3. Antigravity Quota & Warm-up Status

All UI, tray, multi-window `UsageWindow`, Free-tier filtering, unstarted-countdown suppression, and post-warmup auto-refresh logic is implemented in commit `3274fe7`:
- **Pro / Ultra**: Renders up to 4 windows in order: `Gemini (Weekly)`, `Gemini (5h)`, `Claude & GPT (Weekly)`, `Claude & GPT (5h)`.
- **Free**: Filters to a single weekly Gemini window (`Gemini (Weekly)`).
- **Unstarted countdowns**: Windows at `100%` remaining with no active countdown description omit `resets_at` (`None`) instead of showing a rolling `now + window` timer.
- **Warm-up**: Dynamically selects a lightweight Gemini model from the account's available models, returns real errors instead of silently succeeding when no project ID is returned, and triggers an automatic usage refresh on success.

### Remaining Backend Gap (`antigravity-unified` OAuth Client)
- Accounts signed in with the legacy OAuth client (`1071006060591-...`) work with `cloudcode-pa.googleapis.com` (`loadCodeAssist`, `fetchAvailableModels`, `retrieveUserQuotaSummary`, `generateContent`).
- Accounts signed in with the newer `antigravity-unified` OAuth client (`884354919052-...`) are rejected by `cloudcode-pa.googleapis.com` (`GOOGLE_TOS_NOT_SUPPORTED_BY_CLIENT` on `loadCodeAssist`, `403 SUBSCRIPTION_REQUIRED` on `retrieveUserQuotaSummary`), so they cannot resolve their Pro/Free tier, weekly/5h summary buckets, or warm-up project ID through the legacy `cloudcode-pa` endpoints.
- To support `antigravity-unified` tokens identically to legacy tokens, update `get_usage()` and `warmup()` in `src-tauri/src/providers/antigravity.rs` to call the newer unified API endpoints that accept both OAuth client IDs for license tier lookup, quota summary buckets, and minimal 1-token content generation.

## 4. Claude Integration Notes

- **Switching**: Swaps macOS Keychain `"Claude Code-credentials"` (or `~/.claude/.credentials.json` on Windows/Linux) and preserves `~/.claude.json`'s `oauthAccount` entry.
- **Plan & Usage**: Uses Anthropic's OAuth profile and usage endpoints with automatic token refresh when expired. Free/unsubscribed accounts do not expose Pro rate-limit bars and may return `429` if refreshed repeatedly.

## 5. Verification Commands

```bash
cd /Users/barnab/Documents/GitHub/codex-switcher
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib
npm run build
npm test
```
