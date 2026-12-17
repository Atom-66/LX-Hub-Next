import { useState } from "react";
import { RefreshCw, Search } from "lucide-react";

import { api } from "../api";
import { useLanguage } from "../i18n";
import { Button, Card, SectionTitle } from "./ui";
import { useApp } from "../store";
import type { UpdateCheckView } from "../types";

export function UpdateChecker() {
  const { t } = useLanguage();
  const { state } = useApp();
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<UpdateCheckView | null>(null);

  const check = async () => {
    if (checking) return;
    setChecking(true);
    try {
      setResult(await api.checkForUpdates());
    } catch {
      setResult({
        status: "failed",
        currentVersion: state.bootstrap?.appVersion ?? "0.1.0",
        latestVersion: null,
        releaseUrl: null,
      });
    } finally {
      setChecking(false);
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
        disabled={checking}
        onClick={() => void check()}
      >
        {checking ? t("Checking...") : t("Check for updates")}
      </Button>
      {result ? (
        <div className="mt-3 text-[11px] leading-relaxed text-inkMuted">
          {result.status === "available" ? (
            <>
              <p className="text-accent">
                {t("Update available: version {version}.", {
                  version: result.latestVersion ?? "—",
                })}
              </p>
              {result.releaseUrl ? (
                <p className="mt-1 select-all break-all font-mono text-[10px] text-inkFaint">
                  {result.releaseUrl}
                </p>
              ) : null}
            </>
          ) : result.status === "up_to_date" ? (
            <p>{t("LX-Hub is up to date.")}</p>
          ) : (
            <p>{t("Could not check for updates. Check your connection.")}</p>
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
