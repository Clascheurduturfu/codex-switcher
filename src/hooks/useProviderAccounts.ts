import { useState, useEffect, useCallback, useRef } from "react";
import type {
  ExternalProvider,
  KillProviderProcessesResult,
  ProviderAccountInfo,
  ProviderAccountWithUsage,
  ProviderProcessInfo,
  UsageInfo,
  WarmupSummary,
} from "../types";
import { invokeBackend } from "../lib/platform";

export function useProviderAccounts(provider: ExternalProvider) {
  const [accounts, setAccounts] = useState<ProviderAccountWithUsage[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [processInfo, setProcessInfo] = useState<ProviderProcessInfo | null>(null);
  const accountsRef = useRef<ProviderAccountWithUsage[]>([]);

  useEffect(() => {
    accountsRef.current = accounts;
  }, [accounts]);

  const buildUsageError = useCallback(
    (accountId: string, message: string, planType: string | null): UsageInfo => ({
      account_id: accountId,
      plan_type: planType,
      primary_used_percent: null,
      primary_window_minutes: null,
      primary_resets_at: null,
      secondary_used_percent: null,
      secondary_window_minutes: null,
      secondary_resets_at: null,
      has_credits: null,
      unlimited_credits: null,
      credits_balance: null,
      error: message,
    }),
    []
  );

  const loadAccounts = useCallback(
    async (preserveUsage = false) => {
      try {
        setLoading(true);
        setError(null);
        const list = await invokeBackend<ProviderAccountInfo[]>(
          "provider_list_accounts",
          { provider }
        );
        if (preserveUsage) {
          setAccounts((prev) => {
            const map = new Map(
              prev.map((a) => [a.id, { usage: a.usage, usageLoading: a.usageLoading }])
            );
            return list.map((a) => ({
              ...a,
              usage: map.get(a.id)?.usage,
              usageLoading: map.get(a.id)?.usageLoading,
            }));
          });
        } else {
          setAccounts(list.map((a) => ({ ...a, usageLoading: false })));
        }
        return list;
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        return [];
      } finally {
        setLoading(false);
      }
    },
    [provider]
  );

  const refreshSingleUsage = useCallback(
    async (accountId: string) => {
      setAccounts((prev) =>
        prev.map((a) => (a.id === accountId ? { ...a, usageLoading: true } : a))
      );
      try {
        const usage = await invokeBackend<UsageInfo>("provider_get_usage", {
          provider,
          accountId,
        });
        setAccounts((prev) =>
          prev.map((a) =>
            a.id === accountId
              ? {
                  ...a,
                  plan_type: usage.plan_type ?? a.plan_type,
                  usage,
                  usageLoading: false,
                }
              : a
          )
        );
        return usage;
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        setAccounts((prev) =>
          prev.map((a) =>
            a.id === accountId
              ? {
                  ...a,
                  usage: buildUsageError(accountId, message, a.plan_type ?? null),
                  usageLoading: false,
                }
              : a
          )
        );
        throw err;
      }
    },
    [buildUsageError, provider]
  );

  const refreshUsage = useCallback(
    async (list?: ProviderAccountInfo[] | ProviderAccountWithUsage[]) => {
      const targets = list ?? accountsRef.current;
      if (targets.length === 0) return;

      const targetIds = new Set(targets.map((a) => a.id));
      setAccounts((prev) =>
        prev.map((a) => (targetIds.has(a.id) ? { ...a, usageLoading: true } : a))
      );

      await Promise.allSettled(
        targets.map(async (account) => {
          try {
            const usage = await invokeBackend<UsageInfo>("provider_get_usage", {
              provider,
              accountId: account.id,
            });
            setAccounts((prev) =>
              prev.map((a) =>
                a.id === account.id
                  ? {
                      ...a,
                      plan_type: usage.plan_type ?? a.plan_type,
                      usage,
                      usageLoading: false,
                    }
                  : a
              )
            );
          } catch (err) {
            const message = err instanceof Error ? err.message : String(err);
            setAccounts((prev) =>
              prev.map((a) =>
                a.id === account.id
                  ? {
                      ...a,
                      usage: buildUsageError(account.id, message, a.plan_type ?? null),
                      usageLoading: false,
                    }
                  : a
              )
            );
          }
        })
      );
    },
    [buildUsageError, provider]
  );

  const checkProcesses = useCallback(async () => {
    try {
      const info = await invokeBackend<ProviderProcessInfo>(
        "provider_check_processes",
        { provider }
      );
      setProcessInfo(info);
      return info;
    } catch (err) {
      console.error(`Failed to check ${provider} processes:`, err);
      return null;
    }
  }, [provider]);

  const killProcesses = useCallback(
    async (forceClose = false) => {
      const result = await invokeBackend<KillProviderProcessesResult>(
        "provider_kill_processes",
        { provider, forceClose }
      );
      await checkProcesses();
      return result;
    },
    [checkProcesses, provider]
  );

  const openApp = useCallback(async () => {
    await invokeBackend("provider_open_app", { provider });
    setTimeout(() => {
      void checkProcesses();
    }, 1500);
  }, [checkProcesses, provider]);

  const importCurrent = useCallback(
    async (name: string) => {
      const created = await invokeBackend<ProviderAccountInfo>(
        "provider_import_current",
        { provider, name }
      );
      const list = await loadAccounts(true);
      await refreshUsage(list);
      return created;
    },
    [loadAccounts, provider, refreshUsage]
  );

  const importFromFile = useCallback(
    async (path: string, name: string) => {
      const created = await invokeBackend<ProviderAccountInfo>(
        "provider_import_file",
        { provider, path, name }
      );
      const list = await loadAccounts(true);
      await refreshUsage(list);
      return created;
    },
    [loadAccounts, provider, refreshUsage]
  );

  const switchAccount = useCallback(
    async (accountId: string) => {
      await invokeBackend("provider_switch_account", { provider, accountId });
      await loadAccounts(true);
    },
    [loadAccounts, provider]
  );

  const deleteAccount = useCallback(
    async (accountId: string) => {
      await invokeBackend("provider_delete_account", { provider, accountId });
      await loadAccounts(true);
    },
    [loadAccounts, provider]
  );

  const renameAccount = useCallback(
    async (accountId: string, newName: string) => {
      await invokeBackend("provider_rename_account", {
        provider,
        accountId,
        newName,
      });
      await loadAccounts(true);
    },
    [loadAccounts, provider]
  );

  const warmupAccount = useCallback(
    async (accountId: string) => {
      await invokeBackend("provider_warmup_account", { provider, accountId });
    },
    [provider]
  );

  const warmupAllAccounts = useCallback(async () => {
    return await invokeBackend<WarmupSummary>("provider_warmup_all_accounts", {
      provider,
    });
  }, [provider]);

  useEffect(() => {
    void loadAccounts().then((list) => {
      if (list.length > 0) {
        void refreshUsage(list);
      }
    });
    void checkProcesses();
    const procInterval = setInterval(() => {
      void checkProcesses();
    }, 5000);
    return () => clearInterval(procInterval);
  }, [checkProcesses, loadAccounts, refreshUsage]);

  return {
    accounts,
    loading,
    error,
    processInfo,
    loadAccounts,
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
  };
}
