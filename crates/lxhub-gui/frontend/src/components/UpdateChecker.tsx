import { useEffect, useState } from "react";
import {
  Download,
  RefreshCw,
  RotateCw,
  Search,
  ShieldCheck,
  Undo2,
  X,
} from "lucide-react";
import type { UnlistenFn } from "@tauri-apps/api/event";

import { api } from "../api";
import { useLanguage } from "../i18n";
import { Button, Card, SectionTitle, Segmented, Switch } from "./ui";
import { useApp } from "../store";
import type {
  ReleaseChannel,
  UpdatePreferences,
  UpdateStatus,
} from "../types";

function fallbackStatus(phase: string, currentVersion: string, detail?: string | null): UpdateStatus {
  return {
    phase,
    currentVersion,
    latestVersion: null,
    releaseUrl: null,
    releaseName: null,
    releaseNotes: null,
    publishedAt: null,
    installMethod: "unknown",
    canInstall: false,
    updateCommand: null,
    assetName: null,
    canRestart: false,
    errorCode: phase === "failed" ? "invalid_response" : null,
    errorDetail: detail ?? null,
    progress: { downloaded: 0, total: null, percent: null },
    prefs: { autoCheck: true, autoDownload: false, autoInstall: false, channel: "stable" },
    rollbackAvailable: false,
    rollbackVersion: null,
  };
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** index;
  return `${value >= 10 || index === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[index]}`;
}

export function UpdateChecker() {
  const { t } = useLanguage();
  const { state } = useApp();
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [restarting, setRestarting] = useState(false);

  useEffect(() => {
    let active = true;
    let unlisten: UnlistenFn | undefined;
    api
      .getUpdateStatus()
      .then((next) => {
        if (active) setStatus(next);
      })
      .catch(() => {});
    api
      .onUpdateEvent((next) => {
        if (active) setStatus(next);
      })
      .then((fn) => {
        if (!active) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const currentVersion = status?.currentVersion || state.bootstrap?.appVersion || "0.0.0";
  const phase = status?.phase ?? "idle";
  const prefs: UpdatePreferences =
    status?.prefs ?? { autoCheck: true, autoDownload: false, autoInstall: false, channel: "stable" };

  const run = async (action: () => Promise<UpdateStatus>) => {
    if (busy) return;
    setBusy(true);
    try {
      const next = await action();
      setStatus(next);
    } catch (error) {
      setStatus(fallbackStatus("failed", currentVersion, String(error)));
    } finally {
      setBusy(false);
    }
  };

  const savePrefs = async (next: UpdatePreferences) => {
    setStatus((prev) => (prev ? { ...prev, prefs: next } : prev));
    try {
      const updated = await api.setUpdatePreferences(next);
      setStatus(updated);
    } catch (error) {
      setStatus(fallbackStatus("failed", currentVersion, String(error)));
    }
  };

  const errorMessage = (code: string | null): string => {
    switch (code) {
      case "offline":
        return t("No internet connection. Check your network and try again.");
      case "github_unavailable":
        return t("GitHub is unavailable right now. Try again later.");
      case "rate_limited":
        return t("GitHub API rate limit reached. Try again later.");
      case "invalid_repository":
        return t("The update repository address is invalid or the repository is unavailable.");
      case "no_releases":
        return t("No published releases were found.");
      case "tls_certificate":
        return t("Secure connection failed: TLS certificate error.");
      case "invalid_response":
        return t("GitHub returned an invalid response.");
      case "no_compatible_package":
        return t("No compatible update package is available for this system.");
      case "no_updater_manifest":
        return t("The update manifest is missing from the release.");
      case "signature_invalid":
        return t("This update is not signed with a trusted key.");
      case "download_failed":
        return t("The update package could not be downloaded.");
      case "install_failed":
        return t("The update could not be installed.");
      case "rollback_unavailable":
        return t("Rollback is not available for this installation type.");
      case "cancelled":
        return t("The update download was cancelled.");
      default:
        return t("Could not check for updates.");
    }
  };

  const progress = status?.progress ?? { downloaded: 0, total: null, percent: null };
  const percent = progress.percent ?? (progress.total ? (progress.downloaded / progress.total) * 100 : null);
  const downloading = phase === "downloading";
  const working = phase === "verifying" || phase === "installing" || phase === "rolling_back" || busy;
  const progressLabel = (): string => {
    if (percent !== null) {
      const total = progress.total ?? progress.downloaded;
      return t("Progress: {percent}% · {downloaded} / {total}", {
        percent: Math.round(percent),
        downloaded: formatBytes(progress.downloaded),
        total: formatBytes(total),
      });
    }
    return t("Downloaded: {downloaded}", { downloaded: formatBytes(progress.downloaded) });
  };

  return (
    <Card>
      <SectionTitle
        icon={<Search size={16} />}
        title={t("Software updates")}
        subtitle={t(
          "Checks GitHub Releases in the background and installs verified AppImage or native package updates.",
        )}
      />
      <div className="flex flex-col gap-2">
        <Button
          variant="ghost"
          className="w-full"
          icon={<RefreshCw size={15} />}
          disabled={busy || downloading || phase === "installing" || phase === "verifying"}
          onClick={() => void run(() => api.checkForUpdates())}
        >
          {phase === "checking" || busy ? t("Checking...") : t("Check for updates")}
        </Button>

        {status ? (
          <div className="mt-1 text-[11px] leading-relaxed text-inkMuted">
            {phase === "available" || (phase === "failed" && status.latestVersion) ? (
              <div className="flex flex-col gap-2">
                <p className="text-accent">
                  {t("Update available: version {version}.", {
                    version: status.latestVersion ?? "—",
                  })}
                </p>
                {status.releaseNotes ? (
                  <div className="rounded-xl border border-line bg-card/60 p-2.5">
                    <div className="mb-1 text-[10px] uppercase tracking-widest text-inkFaint">
                      {t("What's new")}
                    </div>
                    <pre className="max-h-40 overflow-auto whitespace-pre-wrap font-sans text-[11px] text-inkMuted">
                      {status.releaseNotes}
                    </pre>
                  </div>
                ) : null}
                {status.canInstall ? (
                  <div className="flex flex-wrap gap-2">
                    <Button
                      variant="primary"
                      className="flex-1"
                      icon={<Download size={15} />}
                      disabled={working || downloading}
                      onClick={() => void run(() => api.installUpdate())}
                    >
                      {t("Install update")}
                    </Button>
                    <Button
                      variant="ghost"
                      icon={<Download size={15} />}
                      disabled={working || downloading}
                      onClick={() => void run(() => api.downloadUpdate())}
                    >
                      {t("Download update")}
                    </Button>
                  </div>
                ) : null}
                {status.updateCommand ? (
                  <div>
                    <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                      {t("Update with your package manager")}
                    </div>
                    <code className="mt-1 block select-all break-all rounded-lg border border-line bg-card/60 px-2 py-1.5 font-mono text-[10px] text-ink">
                      {status.updateCommand}
                    </code>
                  </div>
                ) : null}
                {status.releaseUrl ? (
                  <p className="select-all break-all font-mono text-[10px] text-inkFaint">
                    {status.releaseUrl}
                  </p>
                ) : null}
              </div>
            ) : null}

            {phase === "downloaded" ? (
              <div className="flex flex-col gap-2">
                <p className="text-accent">
                  {t("Update {version} has been downloaded and is ready to install.", {
                    version: status.latestVersion ?? "—",
                  })}
                </p>
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="primary"
                    className="flex-1"
                    icon={<Download size={15} />}
                    disabled={working}
                    onClick={() => void run(() => api.installUpdate())}
                  >
                    {t("Install update")}
                  </Button>
                </div>
              </div>
            ) : null}

            {downloading ? (
              <div className="flex flex-col gap-2">
                <p>{t("Downloading update...")}</p>
                <div className="h-2 w-full overflow-hidden rounded-full border border-line bg-card/60">
                  <div
                    className="h-full rounded-full bg-accent transition-all"
                    style={{ width: `${Math.max(0, Math.min(100, percent ?? 0))}%` }}
                  />
                </div>
                <p className="font-mono text-[10px] text-inkFaint">{progressLabel()}</p>
                <Button
                  variant="ghost"
                  className="w-full"
                  icon={<X size={15} />}
                  onClick={() => void run(() => api.cancelUpdateDownload())}
                >
                  {t("Cancel download")}
                </Button>
              </div>
            ) : null}

            {phase === "verifying" ? (
              <div className="flex flex-col gap-2">
                <p className="flex items-center gap-1.5 text-accent">
                  <ShieldCheck size={14} /> {t("Verifying update...")}
                </p>
                <div className="h-2 w-full overflow-hidden rounded-full border border-line bg-card/60">
                  <div className="h-full w-full animate-pulse rounded-full bg-accent/70" />
                </div>
              </div>
            ) : null}

            {phase === "installing" ? (
              <div className="flex flex-col gap-2">
                <p>{t("Installing update...")}</p>
                <div className="h-2 w-full overflow-hidden rounded-full border border-line bg-card/60">
                  <div className="h-full w-full animate-pulse rounded-full bg-accent/70" />
                </div>
              </div>
            ) : null}

            {phase === "rolling_back" ? <p>{t("Rolling back...")}</p> : null}

            {phase === "installed_restart_required" ? (
              <div className="flex flex-col gap-2">
                <p className="text-accent">
                  {t("Update installed. Restart LX-Hub-Next to use version {version}.", {
                    version: status.latestVersion ?? "—",
                  })}
                </p>
                <Button
                  variant="ghost"
                  className="w-full"
                  icon={<RotateCw size={15} />}
                  disabled={restarting}
                  onClick={() => {
                    if (restarting) return;
                    setRestarting(true);
                    void api.restartApp().catch(() => setRestarting(false));
                  }}
                >
                  {t("Restart now")}
                </Button>
              </div>
            ) : null}

            {phase === "up_to_date" ? <p>{t("LX-Hub-Next is up to date.")}</p> : null}

            {phase === "cancelled" ? (
              <p>{t("The update download was cancelled.")}</p>
            ) : null}

            {phase === "failed" ? (
              <div>
                <p className="text-danger">{errorMessage(status.errorCode)}</p>
                {status.errorDetail ? (
                  <p className="mt-1 select-all break-all font-mono text-[10px] text-inkFaint">
                    {status.errorDetail}
                  </p>
                ) : null}
              </div>
            ) : null}

            {status.rollbackAvailable ? (
              <Button
                variant="ghost"
                className="mt-2 w-full"
                icon={<Undo2 size={15} />}
                disabled={working}
                onClick={() => void run(() => api.rollbackUpdate())}
              >
                {t("Rollback to version {version}", {
                  version: status.rollbackVersion ?? "—",
                })}
              </Button>
            ) : null}
          </div>
        ) : null}

        <div className="mt-3 flex flex-col gap-2.5 border-t border-line pt-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-xs font-medium text-ink">{t("Automatic update checks")}</div>
              <p className="mt-0.5 text-[11px] leading-relaxed text-inkFaint">
                {t("Check for updates in the background on startup and every 6 hours.")}
              </p>
            </div>
            <Switch
              checked={prefs.autoCheck}
              disabled={busy}
              onChange={(next) => void savePrefs({ ...prefs, autoCheck: next })}
              label={t("Automatic update checks")}
            />
          </div>
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-xs font-medium text-ink">{t("Download updates automatically")}</div>
              <p className="mt-0.5 text-[11px] leading-relaxed text-inkFaint">
                {t("Download available updates to the cache in the background.")}
              </p>
            </div>
            <Switch
              checked={prefs.autoDownload}
              disabled={busy}
              onChange={(next) => void savePrefs({ ...prefs, autoDownload: next })}
              label={t("Download updates automatically")}
            />
          </div>
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-xs font-medium text-ink">{t("Install updates automatically")}</div>
              <p className="mt-0.5 text-[11px] leading-relaxed text-inkFaint">
                {t("Download, verify and install verified updates automatically.")}
              </p>
            </div>
            <Switch
              checked={prefs.autoInstall}
              disabled={busy}
              onChange={(next) => void savePrefs({ ...prefs, autoInstall: next })}
              label={t("Install updates automatically")}
            />
          </div>
          <div>
            <div className="text-xs font-medium text-ink">{t("Release channel")}</div>
            <Segmented<ReleaseChannel>
              className="mt-1.5 grid grid-cols-2"
              value={prefs.channel}
              options={[
                { value: "stable", label: t("Stable") },
                { value: "prerelease", label: t("Prerelease") },
              ]}
              onChange={(channel) => void savePrefs({ ...prefs, channel })}
            />
            <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
              {t("Stable channel ignores prereleases; prerelease channel includes them.")}
            </p>
          </div>
        </div>
      </div>
    </Card>
  );
}
