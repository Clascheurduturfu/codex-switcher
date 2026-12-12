import { useState, useRef, useEffect, useCallback } from "react";
import type { ExternalProvider, ProviderAccountWithUsage } from "../types";
import { useProviderAccounts } from "../hooks/useProviderAccounts";
import { UsageBar } from "./UsageBar";
import { isTauriRuntime, pickAuthJsonFile, describeFileSource } from "../lib/platform";

interface ProviderTabViewProps {
  provider: ExternalProvider;
}

const PROVIDER_META: Record<
  ExternalProvider,
  {
    label: string;
    appName: string;
    credentialHint: string;
    emptyHint: string;
  }
> = {
  antigravity: {
    label: "Antigravity",
    appName: "Antigravity",
    credentialHint:
      "Reads your active Antigravity token from macOS Keychain or ~/.gemini/jetski-standalone-oauth-token.",
    emptyHint:
      "Snapshot your currently signed-in Antigravity account or import a token JSON file to get started.",
  },
  claude: {
    label: "Claude",
    appName: "Claude",
    credentialHint:
      "Reads your active Claude Code OAuth session from ~/.claude/.credentials.json, macOS Keychain, and ~/.claude.json.",
    emptyHint:
      "Snapshot your currently signed-in Claude account or import a .credentials.json file to get started.",
  },
};

function ProviderAccountCard({
  account,
  appName,
  appRunning,
  masked,
  switching,
  warmingUp,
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
  onSwitch: () => void;
  onWarmup: () => void;
  onRefresh: () => Promise<unknown>;
  onRename: (newName: string) => Promise<void>;
  onDelete: () => void;
  onToggleMask: () => void;
}) {
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [isEditing, setIsEditing] = useState(false);
  const [editName, setEditName] = useState(account.name);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (isEditing && inputRef.current) {
      inputRef.current.focus();
      inputRef.current.select();
    }
  }, [isEditing]);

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

          <div className="flex shrink-0 items-center gap-2">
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
              title="Refresh quota"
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
              {masked ? "👁‍🗨" : "👁"}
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
        <UsageBar usage={account.usage} loading={isRefreshing || account.usageLoading} />
      </div>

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

export function ProviderTabView({ provider }: ProviderTabViewProps) {
  const meta = PROVIDER_META[provider];
  const {
    accounts,
    loading,
    error,
    processInfo,
    refreshUsage,
    refreshSingleUsage,
    checkProcesses,
    killProcesses,
    openApp,
    importCurrent,
    importFromFile,
    switchAccount,
    deleteAccount,
    renameAccount,
    warmupAccount,
    warmupAllAccounts,
  } = useProviderAccounts(provider);

  const [isAddOpen, setIsAddOpen] = useState(false);
  const [addMode, setAddMode] = useState<"current" | "file">("current");
  const [addName, setAddName] = useState("");
  const [addFilePath, setAddFilePath] = useState<string | null>(null);
  const [addLoading, setAddLoading] = useState(false);
  const [addError, setAddError] = useState<string | null>(null);

  const [switchingId, setSwitchingId] = useState<string | null>(null);
  const [pendingSwitchId, setPendingSwitchId] = useState<string | null>(null);
  const [closeModalOpen, setCloseModalOpen] = useState(false);
  const [forceClose, setForceClose] = useState(false);
  const [reopenAfterSwitch, setReopenAfterSwitch] = useState(true);
  const [closingApp, setClosingApp] = useState(false);

  const [isRefreshing, setIsRefreshing] = useState(false);
  const [isWarmingAll, setIsWarmingAll] = useState(false);
  const [warmingUpId, setWarmingUpId] = useState<string | null>(null);
  const [isOpeningApp, setIsOpeningApp] = useState(false);
  const [deleteConfirmId, setDeleteConfirmId] = useState<string | null>(null);
  const [maskedIds, setMaskedIds] = useState<Set<string>>(new Set());
  const [toast, setToast] = useState<{ message: string; isError: boolean } | null>(null);
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const showToast = useCallback((message: string, isError = false) => {
    if (toastTimer.current) clearTimeout(toastTimer.current);
    setToast({ message, isError });
    toastTimer.current = setTimeout(() => setToast(null), isError ? 8000 : 3000);
  }, []);

  const fmtErr = (err: unknown) =>
    err instanceof Error ? err.message : typeof err === "string" ? err : JSON.stringify(err);

  const hasRunning = (processInfo?.count ?? 0) > 0;
  const activeAccount = accounts.find((a) => a.is_active);
  const otherAccounts = accounts.filter((a) => !a.is_active);
  const pendingAccount = accounts.find((a) => a.id === pendingSwitchId);

  const handleSwitch = async (accountId: string) => {
    setSwitchingId(accountId);
    try {
      const latest = await checkProcesses();
      if (latest && !latest.can_switch) {
        setPendingSwitchId(accountId);
        setCloseModalOpen(true);
        return;
      }
      await switchAccount(accountId);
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
      await killProcesses(forceClose);
      const after = await checkProcesses();
      if (after && !after.can_switch) {
        showToast(
          `${meta.appName} is still running. Try enabling Force close.`,
          true
        );
        return;
      }

      if (pendingSwitchId) {
        await switchAccount(pendingSwitchId);
      }

      if (reopenAfterSwitch && isTauriRuntime()) {
        try {
          await openApp();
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
        await importCurrent(addName.trim());
        showToast(`Saved current ${meta.label} session.`);
      } else {
        if (!addFilePath) {
          setAddError("Please select a JSON credentials file.");
          setAddLoading(false);
          return;
        }
        await importFromFile(addFilePath, addName.trim());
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
      await deleteAccount(accountId);
      setDeleteConfirmId(null);
      showToast("Account removed.");
    } catch (err) {
      showToast(`Delete failed: ${fmtErr(err)}`, true);
    }
  };

  return (
    <div className="space-y-5">
      {/* Provider toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-gray-200 bg-white px-4 py-3 dark:border-gray-800 dark:bg-gray-900">
        <div className="flex flex-wrap items-center gap-2">
          <span
            className={`inline-flex items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium ${
              hasRunning
                ? "border-amber-200 bg-amber-50 text-amber-700 dark:border-amber-700 dark:bg-amber-900/30 dark:text-amber-300"
                : "border-green-200 bg-green-50 text-green-700 dark:border-green-700 dark:bg-green-900/30 dark:text-green-300"
            }`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                hasRunning ? "bg-amber-500" : "bg-green-500"
              }`}
            />
            {hasRunning
              ? `${processInfo?.count} ${meta.appName} running`
              : `0 ${meta.appName} running`}
          </span>

          {hasRunning && (
            <button
              onClick={() => {
                setPendingSwitchId(null);
                setCloseModalOpen(true);
              }}
              className="rounded-md border border-red-200 bg-red-50 px-2.5 py-1 text-xs font-medium text-red-700 hover:bg-red-100 dark:border-red-800 dark:bg-red-900/20 dark:text-red-300"
            >
              Close {meta.appName}
            </button>
          )}

          {isTauriRuntime() && !hasRunning && (
            <button
              onClick={async () => {
                setIsOpeningApp(true);
                try {
                  await openApp();
                  showToast(`${meta.appName} opened.`);
                } catch (err) {
                  showToast(`Open failed: ${fmtErr(err)}`, true);
                } finally {
                  setIsOpeningApp(false);
                }
              }}
              disabled={isOpeningApp}
              className="rounded-md border border-green-200 bg-green-50 px-2.5 py-1 text-xs font-medium text-green-700 hover:bg-green-100 disabled:opacity-50 dark:border-green-800 dark:bg-green-900/20 dark:text-green-300"
            >
              {isOpeningApp ? "Opening..." : `Open ${meta.appName}`}
            </button>
          )}
        </div>

        <div className="flex items-center gap-2">
          <button
            onClick={async () => {
              setIsRefreshing(true);
              try {
                await refreshUsage();
                showToast(`${meta.label} quota refreshed.`);
              } finally {
                setIsRefreshing(false);
              }
            }}
            disabled={isRefreshing || accounts.length === 0}
            className="flex h-9 w-9 items-center justify-center rounded-lg bg-gray-100 text-gray-700 hover:bg-gray-200 disabled:opacity-50 dark:bg-gray-800 dark:text-gray-200 dark:hover:bg-gray-700"
            title="Refresh all quotas"
          >
            <span className={isRefreshing ? "animate-spin inline-block" : ""}>↻</span>
          </button>

          <button
            onClick={async () => {
              setIsWarmingAll(true);
              try {
                const summary = await warmupAllAccounts();
                if (summary.failed_account_ids.length === 0) {
                  showToast(`Warm-up sent for ${summary.warmed_accounts} account(s).`);
                } else {
                  showToast(
                    `Warmed ${summary.warmed_accounts}/${summary.total_accounts} (${summary.failed_account_ids.length} failed).`,
                    true
                  );
                }
              } catch (err) {
                showToast(`Warm-up all failed: ${fmtErr(err)}`, true);
              } finally {
                setIsWarmingAll(false);
              }
            }}
            disabled={isWarmingAll || accounts.length === 0}
            className="flex h-9 w-9 items-center justify-center rounded-lg bg-amber-50 text-amber-700 hover:bg-amber-100 disabled:opacity-50 dark:bg-amber-900/20 dark:text-amber-300 dark:hover:bg-amber-900/40"
            title="Warm up all accounts"
          >
            ⚡
          </button>

          <button
            onClick={() => {
              setAddMode("current");
              setAddError(null);
              setIsAddOpen(true);
            }}
            className="h-9 rounded-lg bg-gray-900 px-3.5 text-sm font-medium text-white hover:bg-gray-800 dark:bg-gray-100 dark:text-gray-900 dark:hover:bg-gray-200"
          >
            + Add {meta.label} Account
          </button>
        </div>
      </div>

      {/* Main list */}
      {loading && accounts.length === 0 ? (
        <div className="flex flex-col items-center justify-center py-20">
          <div className="animate-spin h-10 w-10 border-2 border-gray-900 dark:border-gray-100 border-t-transparent rounded-full mb-4" />
          <p className="text-gray-500 dark:text-gray-400">
            Loading {meta.label} accounts...
          </p>
        </div>
      ) : error ? (
        <div className="text-center py-16">
          <div className="text-red-600 dark:text-red-300 mb-2">
            Failed to load {meta.label} accounts
          </div>
          <p className="text-sm text-gray-500 dark:text-gray-400">{error}</p>
        </div>
      ) : accounts.length === 0 ? (
        <div className="text-center py-16">
          <h2 className="text-xl font-semibold text-gray-900 dark:text-gray-100 mb-2">
            No {meta.label} accounts saved yet
          </h2>
          <p className="text-sm text-gray-500 dark:text-gray-400 max-w-md mx-auto mb-6">
            {meta.emptyHint}
          </p>
          <button
            onClick={() => {
              setAddMode("current");
              setAddError(null);
              setIsAddOpen(true);
            }}
            className="px-5 py-2.5 text-sm font-medium rounded-lg bg-gray-900 hover:bg-gray-800 dark:bg-gray-100 dark:hover:bg-gray-200 text-white dark:text-gray-900 transition-colors"
          >
            Import Current {meta.label} Session
          </button>
        </div>
      ) : (
        <div className="space-y-4">
          {activeAccount && (
            <section>
              <h2 className="text-sm font-medium text-gray-500 dark:text-gray-400 uppercase tracking-wider mb-3">
                Active {meta.label} Account
              </h2>
              <ProviderAccountCard
                account={activeAccount}
                appName={meta.appName}
                appRunning={hasRunning}
                masked={maskedIds.has(activeAccount.id)}
                switching={switchingId === activeAccount.id}
                warmingUp={isWarmingAll || warmingUpId === activeAccount.id}
                onSwitch={() => {}}
                onWarmup={async () => {
                  setWarmingUpId(activeAccount.id);
                  try {
                    await warmupAccount(activeAccount.id);
                    showToast(`Warm-up sent for ${activeAccount.name}`);
                  } catch (err) {
                    showToast(`Warm-up failed: ${fmtErr(err)}`, true);
                  } finally {
                    setWarmingUpId(null);
                  }
                }}
                onRefresh={() => refreshSingleUsage(activeAccount.id)}
                onRename={(n) => renameAccount(activeAccount.id, n)}
                onDelete={() => void handleDelete(activeAccount.id)}
                onToggleMask={() =>
                  setMaskedIds((prev) => {
                    const next = new Set(prev);
                    if (next.has(activeAccount.id)) next.delete(activeAccount.id);
                    else next.add(activeAccount.id);
                    return next;
                  })
                }
              />
            </section>
          )}

          {otherAccounts.length > 0 && (
            <section>
              <h2 className="text-sm font-medium text-gray-500 dark:text-gray-400 uppercase tracking-wider mb-3">
                Other {meta.label} Accounts ({otherAccounts.length})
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
                    onSwitch={() => void handleSwitch(account.id)}
                    onWarmup={async () => {
                      setWarmingUpId(account.id);
                      try {
                        await warmupAccount(account.id);
                        showToast(`Warm-up sent for ${account.name}`);
                      } catch (err) {
                        showToast(`Warm-up failed: ${fmtErr(err)}`, true);
                      } finally {
                        setWarmingUpId(null);
                      }
                    }}
                    onRefresh={() => refreshSingleUsage(account.id)}
                    onRename={(n) => renameAccount(account.id, n)}
                    onDelete={() => void handleDelete(account.id)}
                    onToggleMask={() =>
                      setMaskedIds((prev) => {
                        const next = new Set(prev);
                        if (next.has(account.id)) next.delete(account.id);
                        else next.add(account.id);
                        return next;
                      })
                    }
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
                Import JSON File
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
                    Select Credentials JSON
                  </label>
                  <div className="flex gap-2">
                    <div className="flex-1 px-4 py-2.5 bg-gray-50 dark:bg-gray-800 border border-gray-200 dark:border-gray-700 rounded-lg text-sm text-gray-600 dark:text-gray-300 truncate">
                      {describeFileSource(addFilePath)}
                    </div>
                    <button
                      onClick={async () => {
                        const selected = await pickAuthJsonFile();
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

      {/* Toasts */}
      {toast && (
        <div
          className={`fixed bottom-16 left-1/2 -translate-x-1/2 px-4 py-3 rounded-lg shadow-lg text-sm z-50 ${
            toast.isError
              ? "bg-red-600 text-white"
              : "bg-emerald-600 text-white"
          }`}
        >
          {toast.message}
        </div>
      )}
      {deleteConfirmId && (
        <div className="fixed bottom-6 left-1/2 -translate-x-1/2 px-4 py-3 bg-red-600 text-white rounded-lg shadow-lg text-sm z-50">
          Click delete again to confirm removal
        </div>
      )}
    </div>
  );
}
