import { useEffect, useState } from "react";
import { Download, RotateCw, ShieldCheck, X } from "lucide-react";
import type { UnlistenFn } from "@tauri-apps/api/event";

import { api } from "../api";
import { useLanguage } from "../i18n";
import { useApp } from "../store";
import type { UpdateStatus } from "../types";

/** Discreet global update notification shown only when an update needs attention. */
export function UpdateBanner() {
  const { t } = useLanguage();
  const { dispatch } = useApp();
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);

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

  if (!status?.latestVersion) return null;
  const phase = status.phase;
  if (!["available", "downloaded", "installed_restart_required"].includes(phase)) return null;
  const key = `${phase}:${status.latestVersion}`;
  if (dismissed === key) return null;

  const message =
    phase === "downloaded"
      ? t("Update {version} is downloaded and ready to install", {
          version: status.latestVersion,
        })
      : phase === "installed_restart_required"
        ? t("Update {version} is installed — restart to finish", {
            version: status.latestVersion,
          })
        : t("Update {version} is available", { version: status.latestVersion });

  const icon =
    phase === "downloaded" ? (
      <Download size={13} />
    ) : phase === "installed_restart_required" ? (
      <RotateCw size={13} />
    ) : (
      <ShieldCheck size={13} />
    );

  return (
    <div className="flex shrink-0 items-center gap-2 border-b border-accent/25 bg-accent/10 px-5 py-1.5 text-[11px] text-accent">
      <button
        type="button"
        className="flex min-w-0 flex-1 items-center gap-2 text-left hover:text-accentSoft"
        onClick={() => dispatch({ type: "tab", payload: "settings" })}
      >
        {icon}
        <span className="truncate font-medium">{message}</span>
      </button>
      <button
        type="button"
        className="rounded-md p-0.5 text-inkFaint hover:text-ink"
        title={t("Dismiss")}
        onClick={() => setDismissed(key)}
      >
        <X size={13} />
      </button>
    </div>
  );
}
