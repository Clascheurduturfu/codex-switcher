import { useState, useRef, useEffect } from "react";
import type {
  ExternalProvider,
  KillProviderProcessesResult,
  ProviderAccountInfo,
  ProviderAccountWithUsage,
  ProviderProcessInfo,
  UsageInfo,
} from "../types";
import { UsageBar } from "./UsageBar";
import { isTauriRuntime, pickCredentialFile, describeFileSource } from "../lib/platform";

export interface ProviderTabViewProps {
  provider: ExternalProvider;
  accounts: ProviderAccountWithUsage[];
  loading: boolean;
  error: string | null;
  processInfo: ProviderProcessInfo | null;
  maskedIds: Set<string>;
  isWarmingAll: boolean;
  isAddOpen: boolean;
  setIsAddOpen: (open: boolean) => void;
  closeModalOpen: boolean;
  setCloseModalOpen: (open: boolean) => void;
  pendingSwitchId: string | null;
  setPendingSwitchId: (id: string | null) => void;
  onToggleMask: (accountId: string) => void;
  onRefreshSingle: (accountId: string) => Promise<UsageInfo | null>;
  onCheckProcesses: () => Promise<ProviderProcessInfo | null>;
  onKillProcesses: (forceClose: boolean) => Promise<KillProviderProcessesResult>;
  onOpenApp: () => Promise<void>;
  onImportCurrent: (name: string) => Promise<ProviderAccountInfo>;
  onImportFile: (path: string, name: string) => Promise<ProviderAccountInfo>;
  onSwitchAccount: (accountId: string) => Promise<void>;
  onDeleteAccount: (accountId: string) => Promise<void>;
  onRenameAccount: (accountId: string, newName: string) => Promise<void>;
  onWarmupAccount: (accountId: string) => Promise<void>;
  showToast: (message: string, isError?: boolean) => void;
}

const PROVIDER_META: Record<
  ExternalProvider,
  {
    label: string;
    appName: string;
    credentialHint: string;
    emptyHint: string;
    primaryLabel?: string;
    secondaryLabel?: string;
  }
> = {
  antigravity: {
    label: "Antigravity",
    appName: "Antigravity",
    credentialHint:
      "Reads your active Antigravity token from macOS Keychain or ~/.gemini/jetski-standalone-oauth-token.",
    emptyHint:
      "Snapshot your currently signed-in Antigravity account or import a token file to get started.",
    primaryLabel: "Gemini",
    secondaryLabel: "Claude & GPT (Weekly)",
  },
  claude: {
    label: "Claude",
    appName: "Claude",
    credentialHint:
      "Snapshots your active Claude Desktop session (Cookies & config) and matching Claude Code CLI OAuth credentials.",
    emptyHint:
      "Snapshot your currently signed-in Claude Desktop / Claude Code session or import a credentials file to get started.",
    primaryLabel: "5h limit",
    secondaryLabel: "7d limit",
  },
};

function formatLastRefresh(date: Date | null): string {
  if (!date) return "Never";
  const diff = Math.floor((Date.now() - date.getTime()) / 1000);
  if (diff < 5) return "Just now";
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return date.toLocaleDateString();
}

function ProviderAccountCard({
  account,
  appName,
  appRunning,
  masked,
  switching,
  warmingUp,
  primaryLabel,
  secondaryLabel,
  onSwitch,
  onWarmup,
  onRefresh,
  onRename,
  onDelete,
  onToggleMask,
}: {
  account: ProviderAccountWithUsage;
  appName: string;
  appRunning: boolean;
  masked: boolean;
  switching: boolean;
  warmingUp: boolean;
  primaryLabel?: string;
  secondaryLabel?: string;
  onSwitch: () => void;
  onWarmup: () => void;
  onRefresh: () => Promise<unknown>;
  onRename: (newName: string) => Promise<void>;
  onDelete: () => void;
  onToggleMask: () => void;
}) {
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [lastRefresh, setLastRefresh] = useState<Date | null>(
    account.usage && !account.usage.error ? new Date() : null
  );
  const [isEditing, setIsEditing] = useState(false);
  const [editName, setEditName] = useState(account.name);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (isEditing && inputRef.current) {
      inputRef.current.focus();
      inputRef.current.select();
    }
  }, [isEditing]);

  useEffect(() => {
    if (account.usage && !account.usage.error) {
      setLastRefresh(new Date());
    }
  }, [account.usage]);

  const handleRename = async () => {
    const trimmed = editName.trim();
    if (trimmed && trimmed !== account.name) {
      try {
        await onRename(trimmed);
      } catch {
        setEditName(account.name);
      }
    } else {
      setEditName(account.name);
    }
    setIsEditing(false);
  };

  const planDisplay = account.plan_type
    ? account.plan_type.charAt(0).toUpperCase() + account.plan_type.slice(1)
    : "OAuth";

  const planColors: Record<string, string> = {
    ultra:
      "bg-purple-50 text-purple-700 border-purple-200 dark:bg-purple-900/30 dark:text-purple-300 dark:border-purple-700",
    max: "bg-purple-50 text-purple-700 border-purple-200 dark:bg-purple-900/30 dark:text-purple-300 dark:border-purple-700",
    pro: "bg-indigo-50 text-indigo-700 border-indigo-200 dark:bg-indigo-900/30 dark:text-indigo-300 dark:border-indigo-700",
    standard:
      "bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-emerald-900/30 dark:text-emerald-300 dark:border-emerald-700",
    team: "bg-blue-50 text-blue-700 border-blue-200 dark:bg-blue-900/30 dark:text-blue-300 dark:border-blue-700",
    enterprise:
      "bg-amber-50 text-amber-700 border-amber-200 dark:bg-amber-900/30 dark:text-amber-300 dark:border-amber-700",
    desktop:
      "bg-gray-50 text-gray-600 border-gray-200 dark:bg-gray-800 dark:text-gray-300 dark:border-gray-700",
    free: "bg-gray-50 text-gray-600 border-gray-200 dark:bg-gray-800 dark:text-gray-300 dark:border-gray-700",
  };
  const planColorClass =
    planColors[account.plan_type?.toLowerCase() ?? ""] ?? planColors.free;

  return (
    <div
      className={`relative rounded-xl border p-5 transition-all duration-200 ${
        account.is_active
          ? "bg-white dark:bg-gray-900 border-emerald-400 shadow-sm"
          : "bg-white dark:bg-gray-900 border-gray-200 dark:border-gray-700 hover:border-gray-300 dark:hover:border-gray-600"
      }`}
    >
      <div className="mb-3 min-w-0">
        <div className="mb-1 flex min-w-0 flex-wrap items-center gap-2">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            {account.is_active && (
              <span className="flex h-2 w-2 shrink-0">
                <span className="relative inline-flex h-2 w-2 rounded-full bg-green-500" />
              </span>
            )}
            {isEditing ? (
              <input
                ref={inputRef}
                type="text"
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
                onBlur={() => void handleRename()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void handleRename();
                  if (e.key === "Escape") {
                    setEditName(account.name);
                    setIsEditing(false);
                  }
                }}
                className="min-w-0 w-full rounded border border-gray-300 bg-gray-100 px-2 py-0.5 font-semibold text-gray-900 focus:border-gray-500 focus:outline-none dark:border-gray-700 dark:bg-gray-800 dark:text-gray-100"
              />
            ) : (
              <h3
                className="min-w-0 flex-1 truncate cursor-pointer font-semibold text-gray-900 hover:text-gray-600 dark:text-gray-100 dark:hover:text-gray-300"
                onClick={() => {
                  if (masked) return;
                  setEditName(account.name);
                  setIsEditing(true);
                }}
                title={masked ? undefined : `${account.name} — click to rename`}
              >
                <span className={masked ? "blur-sm select-none" : ""}>{account.name}</span>
              </h3>
            )}
          </div>

          <div className="flex shrink-0 items-center justify-end gap-2">
            <button
              onClick={async () => {
                setIsRefreshing(true);
                try {
                  await onRefresh();
                } finally {
                  setIsRefreshing(false);
                }
              }}
              disabled={isRefreshing}
              className="p-1 text-gray-400 dark:text-gray-500 hover:text-gray-600 dark:hover:text-gray-300 transition-colors disabled:opacity-50"
              title="Refresh usage"
            >
              <span
                className={`inline-block h-4 w-4 text-base leading-none ${
                  isRefreshing ? "animate-spin" : ""
                }`}
              >
                ↻
              </span>
            </button>
            <button
              onClick={onToggleMask}
              className="p-1 text-gray-400 dark:text-gray-500 hover:text-gray-600 dark:hover:text-gray-300 transition-colors"
              title={masked ? "Show info" : "Hide info"}
            >
              {masked ? (
                <svg className="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                  <path
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeWidth={2}
                    d="M13.875 18.825A10.05 10.05 0 0112 19c-4.478 0-8.268-2.943-9.543-7a9.97 9.97 0 011.563-3.029m5.858.908a3 3 0 114.243 4.243M9.878 9.878l4.242 4.242M9.88 9.88l-3.29-3.29m7.532 7.532l3.29 3.29M3 3l3.59 3.59m0 0A9.953 9.953 0 0112 5c4.478 0 8.268 2.943 9.543 7a10.025 10.025 0 01-4.132 5.411m0 0L21 21"
                  />
                </svg>
              ) : (
                <svg className="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                  <path
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeWidth={2}
                    d="M15 12a3 3 0 11-6 0 3 3 0 016 0z"
                  />
                  <path
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeWidth={2}
                    d="M2.458 12C3.732 7.943 7.523 5 12 5c4.478 0 8.268 2.943 9.542 7-1.274 4.057-5.064 7-9.542 7-4.477 0-8.268-2.943-9.542-7z"
                  />
                </svg>
              )}
            </button>
            <span
              className={`px-2.5 py-1 text-xs font-medium rounded-full border ${planColorClass}`}
            >
              {planDisplay}
            </span>
          </div>
        </div>

        {account.email && (
          <p className="min-w-0 truncate text-sm text-gray-500 dark:text-gray-400">
            <span className={masked ? "blur-sm select-none" : ""}>{account.email}</span>
          </p>
        )}
      </div>

      <div className="mb-3">
        <UsageBar
          usage={account.usage}
          loading={isRefreshing || account.usageLoading}
          primaryLabel={primaryLabel}
          secondaryLabel={secondaryLabel}
          rawError
        />
      </div>

      {lastRefresh && (
        <div className="flex items-center justify-between text-xs text-gray-400 dark:text-gray-500 mb-3">
          <span>Last updated: {formatLastRefresh(lastRefresh)}</span>
        </div>
      )}

      <div className="flex gap-2 mt-3">
        {account.is_active ? (
          <button
            disabled
            className="flex-1 px-4 py-2 text-sm font-medium rounded-lg bg-gray-100 dark:bg-gray-800 text-gray-500 dark:text-gray-400 border border-gray-200 dark:border-gray-700 cursor-default"
          >
            ✓ Active
          </button>
        ) : (
          <button
            onClick={onSwitch}
            disabled={switching}
            className={`flex-1 flex items-center justify-center gap-1.5 px-4 py-2 text-sm font-medium rounded-lg transition-colors disabled:opacity-50 ${
              appRunning
                ? "bg-blue-100 hover:bg-blue-200 dark:bg-blue-900/30 dark:hover:bg-blue-900/50 text-blue-800 dark:text-blue-300"
                : "bg-gray-900 hover:bg-gray-800 dark:bg-gray-100 dark:hover:bg-gray-200 text-white dark:text-gray-900"
            }`}
            title={
              appRunning
                ? `Close running ${appName} and switch account`
                : `Switch ${appName} account`
            }
          >
            {appRunning && !switching && (
              <svg
                className="h-4 w-4"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth={2}
                aria-hidden="true"
              >
                <path
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  d="M12 9v4m0 4h.01M10.3 3.9 1.8 18.1A2 2 0 003.5 21h17a2 2 0 001.7-2.9L13.7 3.9a2 2 0 00-3.4 0Z"
                />
              </svg>
            )}
            {switching ? "Switching..." : "Switch"}
          </button>
        )}
        <button
          onClick={onWarmup}
          disabled={warmingUp}
          className={`px-3 py-2 text-sm rounded-lg transition-colors ${
            warmingUp
              ? "bg-amber-100 dark:bg-amber-900/30 text-amber-500 dark:text-amber-300"
              : "bg-amber-50 dark:bg-amber-900/20 hover:bg-amber-100 dark:hover:bg-amber-900/40 text-amber-700 dark:text-amber-300"
          }`}
          title="Send minimal warm-up request"
        >
          ⚡
        </button>
        <button
          onClick={onDelete}
          className="px-3 py-2 text-sm rounded-lg bg-red-50 dark:bg-red-900/20 hover:bg-red-100 dark:hover:bg-red-900/40 text-red-600 dark:text-red-300 transition-colors"
          title="Remove account"
        >
          ✕
        </button>
      </div>
    </div>
  );
}

export function ProviderTabView({
  provider,
  accounts,
  loading,
  error,
  processInfo,
  maskedIds,
  isWarmingAll,
  isAddOpen,
  setIsAddOpen,
  closeModalOpen,
  setCloseModalOpen,
  pendingSwitchId,
  setPendingSwitchId,
  onToggleMask,
  onRefreshSingle,
  onCheckProcesses,
  onKillProcesses,
  onOpenApp,
  onImportCurrent,
  onImportFile,
  onSwitchAccount,
  onDeleteAccount,
  onRenameAccount,
  onWarmupAccount,
  showToast,
}: ProviderTabViewProps) {
  const meta = PROVIDER_META[provider];

  const [addMode, setAddMode] = useState<"current" | "file">("current");
  const [addName, setAddName] = useState("");
  const [addFilePath, setAddFilePath] = useState<string | null>(null);
  const [addLoading, setAddLoading] = useState(false);
  const [addError, setAddError] = useState<string | null>(null);

  const [switchingId, setSwitchingId] = useState<string | null>(null);
  const [forceClose, setForceClose] = useState(false);
  const [reopenAfterSwitch, setReopenAfterSwitch] = useState(true);
  const [closingApp, setClosingApp] = useState(false);

  const [warmingUpId, setWarmingUpId] = useState<string | null>(null);
  const [deleteConfirmId, setDeleteConfirmId] = useState<string | null>(null);

  const fmtErr = (err: unknown) =>
    err instanceof Error ? err.message : typeof err === "string" ? err : JSON.stringify(err);

  const hasRunning = (processInfo?.count ?? 0) > 0;
  const activeAccount = accounts.find((a) => a.is_active);
  const otherAccounts = accounts.filter((a) => !a.is_active);
  const pendingAccount = accounts.find((a) => a.id === pendingSwitchId);

  const handleSwitch = async (accountId: string) => {
    setSwitchingId(accountId);
    try {
      const latest = await onCheckProcesses();
      if (latest && !latest.can_switch) {
        setPendingSwitchId(accountId);
        setCloseModalOpen(true);
        return;
      }
      await onSwitchAccount(accountId);
      showToast(`Switched ${meta.label} account.`);
    } catch (err) {
      showToast(`Switch failed: ${fmtErr(err)}`, true);
    } finally {
      setSwitchingId(null);
    }
  };

  const handleConfirmCloseAndSwitch = async () => {
    setClosingApp(true);
    try {
      await onKillProcesses(forceClose);
      const after = await onCheckProcesses();
      if (after && !after.can_switch) {
        showToast(
          `${meta.appName} is still running. Try enabling Force close.`,
          true
        );
        return;
      }

      if (pendingSwitchId) {
        await onSwitchAccount(pendingSwitchId);
      }

      if (reopenAfterSwitch && isTauriRuntime()) {
        try {
          await onOpenApp();
          showToast(
            pendingSwitchId
              ? `Switched ${meta.label} account and reopened ${meta.appName}.`
              : `${meta.appName} restarted.`
          );
        } catch (err) {
          showToast(
            `Switched account, but reopening ${meta.appName} failed: ${fmtErr(err)}`,
            true
          );
        }
      } else {
        showToast(
          pendingSwitchId
            ? `Closed ${meta.appName} and switched account.`
            : `Closed ${meta.appName}.`
        );
      }
      setCloseModalOpen(false);
      setPendingSwitchId(null);
    } catch (err) {
      showToast(`Action failed: ${fmtErr(err)}`, true);
    } finally {
      setClosingApp(false);
    }
  };

  const handleAddSubmit = async () => {
    setAddLoading(true);
    setAddError(null);
    try {
      if (addMode === "current") {
        await onImportCurrent(addName.trim());
        showToast(`Saved current ${meta.label} session.`);
      } else {
        if (!addFilePath) {
          setAddError("Please select a credentials file.");
          setAddLoading(false);
          return;
        }
        await onImportFile(addFilePath, addName.trim());
        showToast(`Imported ${meta.label} account.`);
      }
      setAddName("");
      setAddFilePath(null);
      setIsAddOpen(false);
    } catch (err) {
      setAddError(fmtErr(err));
    } finally {
      setAddLoading(false);
    }
  };

  const handleDelete = async (accountId: string) => {
    if (deleteConfirmId !== accountId) {
      setDeleteConfirmId(accountId);
      setTimeout(() => setDeleteConfirmId(null), 3000);
      return;
    }
    try {
      await onDeleteAccount(accountId);
      setDeleteConfirmId(null);
      showToast("Account removed.");
    } catch (err) {
      showToast(`Delete failed: ${fmtErr(err)}`, true);
    }
  };

  return (
    <>
      {loading && accounts.length === 0 ? (
        <div className="flex flex-col items-center justify-center py-20">
          <div className="animate-spin h-10 w-10 border-2 border-gray-900 dark:border-gray-100 border-t-transparent rounded-full mb-4" />
          <p className="text-gray-500 dark:text-gray-400">
            Loading {meta.label} accounts...
          </p>
        </div>
      ) : error ? (
        <div className="text-center py-20">
          <div className="text-red-600 dark:text-red-300 mb-2">
            Failed to load {meta.label} accounts
          </div>
          <p className="text-sm text-gray-500 dark:text-gray-400">{error}</p>
        </div>
      ) : accounts.length === 0 ? (
        <div className="text-center py-20">
          <div className="h-16 w-16 rounded-2xl bg-gray-100 dark:bg-gray-800 flex items-center justify-center mx-auto mb-4">
            <span className="text-3xl">👤</span>
          </div>
          <h2 className="text-xl font-semibold text-gray-900 dark:text-gray-100 mb-2">
            No {meta.label} accounts yet
          </h2>
          <p className="text-gray-500 dark:text-gray-400 max-w-md mx-auto mb-6">
            {meta.emptyHint}
          </p>
          <button
            onClick={() => {
              setAddMode("current");
              setAddError(null);
              setIsAddOpen(true);
            }}
            className="px-6 py-3 text-sm font-medium rounded-lg bg-gray-900 hover:bg-gray-800 dark:bg-gray-100 dark:hover:bg-gray-200 text-white dark:text-gray-900 transition-colors"
          >
            Add Account
          </button>
        </div>
      ) : (
        <div className="space-y-4">
          {activeAccount && (
            <section>
              <h2 className="text-sm font-medium text-gray-500 dark:text-gray-400 uppercase tracking-wider mb-4">
                Active Account
              </h2>
              <ProviderAccountCard
                account={activeAccount}
                appName={meta.appName}
                appRunning={hasRunning}
                masked={maskedIds.has(activeAccount.id)}
                switching={switchingId === activeAccount.id}
                warmingUp={isWarmingAll || warmingUpId === activeAccount.id}
                primaryLabel={meta.primaryLabel}
                secondaryLabel={meta.secondaryLabel}
                onSwitch={() => {}}
                onWarmup={async () => {
                  setWarmingUpId(activeAccount.id);
                  try {
                    await onWarmupAccount(activeAccount.id);
                    showToast(`Warm-up sent for ${activeAccount.name}`);
                  } catch (err) {
                    showToast(`Warm-up failed: ${fmtErr(err)}`, true);
                  } finally {
                    setWarmingUpId(null);
                  }
                }}
                onRefresh={() => onRefreshSingle(activeAccount.id)}
                onRename={(n) => onRenameAccount(activeAccount.id, n)}
                onDelete={() => void handleDelete(activeAccount.id)}
                onToggleMask={() => onToggleMask(activeAccount.id)}
              />
            </section>
          )}

          {otherAccounts.length > 0 && (
            <section>
              <h2 className="text-sm font-medium text-gray-500 dark:text-gray-400 uppercase tracking-wider mb-4">
                Other Accounts ({otherAccounts.length})
              </h2>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                {otherAccounts.map((account) => (
                  <ProviderAccountCard
                    key={account.id}
                    account={account}
                    appName={meta.appName}
                    appRunning={hasRunning}
                    masked={maskedIds.has(account.id)}
                    switching={switchingId === account.id}
                    warmingUp={isWarmingAll || warmingUpId === account.id}
                    primaryLabel={meta.primaryLabel}
                    secondaryLabel={meta.secondaryLabel}
                    onSwitch={() => void handleSwitch(account.id)}
                    onWarmup={async () => {
                      setWarmingUpId(account.id);
                      try {
                        await onWarmupAccount(account.id);
                        showToast(`Warm-up sent for ${account.name}`);
                      } catch (err) {
                        showToast(`Warm-up failed: ${fmtErr(err)}`, true);
                      } finally {
                        setWarmingUpId(null);
                      }
                    }}
                    onRefresh={() => onRefreshSingle(account.id)}
                    onRename={(n) => onRenameAccount(account.id, n)}
                    onDelete={() => void handleDelete(account.id)}
                    onToggleMask={() => onToggleMask(account.id)}
                  />
                ))}
              </div>
            </section>
          )}
        </div>
      )}

      {/* Add Account Modal */}
      {isAddOpen && (
        <div className="fixed inset-0 bg-black/40 flex items-center justify-center z-50">
          <div className="bg-white dark:bg-gray-900 border border-gray-200 dark:border-gray-700 rounded-2xl w-full max-w-md mx-4 shadow-xl">
            <div className="flex items-center justify-between p-5 border-b border-gray-100 dark:border-gray-800">
              <h2 className="text-lg font-semibold text-gray-900 dark:text-gray-100">
                Add {meta.label} Account
              </h2>
              <button
                onClick={() => setIsAddOpen(false)}
                className="text-gray-400 hover:text-gray-600 dark:hover:text-gray-300"
              >
                ✕
              </button>
            </div>

            <div className="flex border-b border-gray-100 dark:border-gray-800">
              <button
                onClick={() => {
                  setAddMode("current");
                  setAddError(null);
                }}
                className={`flex-1 px-4 py-3 text-sm font-medium ${
                  addMode === "current"
                    ? "text-gray-900 dark:text-gray-100 border-b-2 border-gray-900 dark:border-gray-100 -mb-px"
                    : "text-gray-400 hover:text-gray-600"
                }`}
              >
                Current Session
              </button>
              <button
                onClick={() => {
                  setAddMode("file");
                  setAddError(null);
                }}
                className={`flex-1 px-4 py-3 text-sm font-medium ${
                  addMode === "file"
                    ? "text-gray-900 dark:text-gray-100 border-b-2 border-gray-900 dark:border-gray-100 -mb-px"
                    : "text-gray-400 hover:text-gray-600"
                }`}
              >
                Import File
              </button>
            </div>

            <div className="p-5 space-y-4">
              <div>
                <label className="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">
                  Account Name (optional)
                </label>
                <input
                  type="text"
                  value={addName}
                  onChange={(e) => setAddName(e.target.value)}
                  placeholder="Leave blank to use email"
                  className="w-full px-4 py-2.5 bg-white dark:bg-gray-800 border border-gray-200 dark:border-gray-700 rounded-lg text-gray-900 dark:text-gray-100 placeholder-gray-400 focus:outline-none focus:border-gray-400"
                />
              </div>

              {addMode === "current" ? (
                <p className="text-sm text-gray-500 dark:text-gray-400">
                  {meta.credentialHint}
                </p>
              ) : (
                <div>
                  <label className="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">
                    Select Credentials File
                  </label>
                  <div className="flex gap-2">
                    <div className="flex-1 px-4 py-2.5 bg-gray-50 dark:bg-gray-800 border border-gray-200 dark:border-gray-700 rounded-lg text-sm text-gray-600 dark:text-gray-300 truncate">
                      {describeFileSource(addFilePath)}
                    </div>
                    <button
                      onClick={async () => {
                        const selected = await pickCredentialFile();
                        if (typeof selected === "string") setAddFilePath(selected);
                      }}
                      className="px-4 py-2.5 bg-gray-100 hover:bg-gray-200 dark:bg-gray-800 dark:hover:bg-gray-700 border border-gray-200 dark:border-gray-700 rounded-lg text-sm font-medium text-gray-700 dark:text-gray-200"
                    >
                      Browse...
                    </button>
                  </div>
                </div>
              )}

              {addError && (
                <div className="p-3 bg-red-50 dark:bg-red-900/20 border border-red-200 dark:border-red-700 rounded-lg text-red-600 dark:text-red-300 text-sm">
                  {addError}
                </div>
              )}
            </div>

            <div className="flex gap-3 p-5 border-t border-gray-100 dark:border-gray-800">
              <button
                onClick={() => setIsAddOpen(false)}
                className="flex-1 px-4 py-2.5 text-sm font-medium rounded-lg bg-gray-100 hover:bg-gray-200 dark:bg-gray-800 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-200"
              >
                Cancel
              </button>
              <button
                onClick={() => void handleAddSubmit()}
                disabled={addLoading}
                className="flex-1 px-4 py-2.5 text-sm font-medium rounded-lg bg-gray-900 hover:bg-gray-800 dark:bg-gray-100 dark:hover:bg-gray-200 text-white dark:text-gray-900 disabled:opacity-50"
              >
                {addLoading
                  ? "Saving..."
                  : addMode === "current"
                    ? "Save Current Session"
                    : "Import File"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Close App & Switch Confirmation Modal */}
      {closeModalOpen && (
        <div className="fixed inset-0 bg-black/40 flex items-center justify-center z-50">
          <div className="bg-white dark:bg-gray-900 border border-gray-200 dark:border-gray-700 rounded-2xl w-full max-w-md mx-4 shadow-xl">
            <div className="p-5 border-b border-gray-100 dark:border-gray-800">
              <h2 className="text-lg font-semibold text-gray-900 dark:text-gray-100">
                Close {meta.appName} before switching?
              </h2>
            </div>
            <div className="p-5 space-y-3">
              <p className="text-sm text-gray-600 dark:text-gray-300">
                {processInfo?.count ?? 0} {meta.appName} process
                {(processInfo?.count ?? 0) === 1 ? " is" : "es are"} currently running.{" "}
                {pendingAccount
                  ? `Close ${meta.appName} to swap auth tokens to "${pendingAccount.name}".`
                  : `Close running ${meta.appName} processes now?`}
              </p>

              <label className="flex items-center gap-2 text-sm text-gray-700 dark:text-gray-200">
                <input
                  type="checkbox"
                  checked={reopenAfterSwitch}
                  onChange={(e) => setReopenAfterSwitch(e.target.checked)}
                  className="h-4 w-4 accent-emerald-600"
                />
                Reopen {meta.appName} after switching
              </label>

              <label className="flex items-center gap-2 text-sm text-gray-700 dark:text-gray-200">
                <input
                  type="checkbox"
                  checked={forceClose}
                  onChange={(e) => setForceClose(e.target.checked)}
                  className="h-4 w-4 accent-red-600"
                />
                Force close (SIGKILL)
              </label>
            </div>
            <div className="flex justify-end gap-3 p-5 border-t border-gray-100 dark:border-gray-800">
              <button
                onClick={() => {
                  setCloseModalOpen(false);
                  setPendingSwitchId(null);
                }}
                disabled={closingApp}
                className="px-4 py-2 text-sm font-medium rounded-lg bg-gray-100 hover:bg-gray-200 dark:bg-gray-800 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-200"
              >
                Cancel
              </button>
              <button
                onClick={() => void handleConfirmCloseAndSwitch()}
                disabled={closingApp}
                className={`px-4 py-2 text-sm font-medium rounded-lg text-white disabled:opacity-50 ${
                  forceClose
                    ? "bg-red-600 hover:bg-red-700"
                    : "bg-orange-600 hover:bg-orange-700"
                }`}
              >
                {closingApp
                  ? "Closing..."
                  : pendingAccount
                    ? `Close & Switch to ${pendingAccount.name}`
                    : `Close ${meta.appName}`}
              </button>
            </div>
          </div>
        </div>
      )}

      {deleteConfirmId && (
        <div className="fixed bottom-6 left-1/2 -translate-x-1/2 px-4 py-3 bg-red-600 text-white rounded-lg shadow-lg text-sm z-50">
          Click delete again to confirm removal
        </div>
      )}
    </>
  );
}
