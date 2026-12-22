import { useState } from "react";
import { Download, RefreshCw, RotateCw, Search } from "lucide-react";

import { api } from "../api";
import { useLanguage } from "../i18n";
import { Button, Card, SectionTitle } from "./ui";
import { useApp } from "../store";
import type { UpdateCheckView } from "../types";

function failedFallback(currentVersion: string, detail?: string | null): UpdateCheckView {
  return {
    status: "failed",
    currentVersion,
    latestVersion: null,
    releaseUrl: null,
    releaseName: null,
    releaseNotes: null,
    publishedAt: null,
    errorCode: "invalid_response",
    errorDetail: detail ?? null,
    installMethod: "unknown",
    canInstall: false,
    updateCommand: null,
    assetName: null,
    canRestart: false,
  };
}

export function UpdateChecker() {
  const { t } = useLanguage();
  const { state } = useApp();
  const [checking, setChecking] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [result, setResult] = useState<UpdateCheckView | null>(null);

  const currentVersion = result?.currentVersion || state.bootstrap?.appVersion || "0.0.0";

  const check = async () => {
    if (checking || installing) return;
    setChecking(true);
    try {
      setResult(await api.checkForUpdates());
    } catch (error) {
      setResult(failedFallback(currentVersion, String(error)));
    } finally {
      setChecking(false);
    }
  };

  const install = async () => {
    if (installing) return;
    setInstalling(true);
    try {
      setResult(await api.installUpdate());
    } catch (error) {
      setResult(failedFallback(currentVersion, String(error)));
    } finally {
      setInstalling(false);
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
      case "download_failed":
        return t("The update package could not be downloaded.");
      case "install_failed":
        return t("The update could not be installed.");
      default:
        return t("Could not check for updates.");
    }
  };

  return (
    <Card>
      <SectionTitle
        icon={<Search size={16} />}
        title={t("Software updates")}
        subtitle={t("Checks GitHub Releases only when you ask; nothing runs in the background.")}
      />
      <Button
        variant="ghost"
        className="w-full"
        icon={<RefreshCw size={15} />}
        disabled={checking || installing}
        onClick={() => void check()}
      >
        {checking ? t("Checking...") : t("Check for updates")}
      </Button>
      {result ? (
        <div className="mt-3 text-[11px] leading-relaxed text-inkMuted">
          {result.status === "available" ? (
            <div className="flex flex-col gap-2">
              <p className="text-accent">
                {t("Update available: version {version}.", {
                  version: result.latestVersion ?? "—",
                })}
              </p>
              {result.releaseNotes ? (
                <div className="rounded-xl border border-line bg-card/60 p-2.5">
                  <div className="mb-1 text-[10px] uppercase tracking-widest text-inkFaint">
                    {t("What's new")}
                  </div>
                  <pre className="max-h-40 overflow-auto whitespace-pre-wrap font-sans text-[11px] text-inkMuted">
                    {result.releaseNotes}
                  </pre>
                </div>
              ) : null}
              {result.canInstall ? (
                <Button
                  variant="ghost"
                  className="w-full"
                  icon={<Download size={15} />}
                  disabled={installing}
                  onClick={() => void install()}
                >
                  {installing ? t("Installing update...") : t("Install update")}
                </Button>
              ) : null}
              {result.updateCommand ? (
                <div>
                  <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                    {t("Update with your package manager")}
                  </div>
                  <code className="mt-1 block select-all break-all rounded-lg border border-line bg-card/60 px-2 py-1.5 font-mono text-[10px] text-ink">
                    {result.updateCommand}
                  </code>
                </div>
              ) : null}
              {result.releaseUrl ? (
                <p className="select-all break-all font-mono text-[10px] text-inkFaint">
                  {result.releaseUrl}
                </p>
              ) : null}
            </div>
          ) : result.status === "installed_restart_required" ? (
            <div className="flex flex-col gap-2">
              <p className="text-accent">
                {t("Update installed. Restart LX-Hub-Next to use version {version}.", {
                  version: result.latestVersion ?? "—",
                })}
              </p>
              <Button
                variant="ghost"
                className="w-full"
                icon={<RotateCw size={15} />}
                onClick={() => void api.restartApp()}
              >
                {t("Restart now")}
              </Button>
            </div>
          ) : result.status === "up_to_date" ? (
            <p>{t("LX-Hub-Next is up to date.")}</p>
          ) : (
            <div>
              <p>{errorMessage(result.errorCode)}</p>
              {result.errorDetail ? (
                <p className="mt-1 select-all break-all font-mono text-[10px] text-inkFaint">
                  {result.errorDetail}
                </p>
              ) : null}
            </div>
          )}
          <p className="mt-1 text-inkFaint">
            {t("Current version: {version}", {
              version: result.currentVersion || state.bootstrap?.appVersion || "—",
            })}
          </p>
        </div>
      ) : null}
    </Card>
  );
}
