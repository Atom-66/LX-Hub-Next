import { useLanguage } from "../i18n";
import { Activity, Check, Copy, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { api } from "../api";
import {
  Button,
  Card,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  SectionTitle,
  Stage,
} from "../components/ui";
import { useApp } from "../store";

export function DiagnosticsPage() {
  const { t, deviceText } = useLanguage();
  const { state, call } = useApp();
  const { diagnostics } = state;
  const report = diagnostics.text.split("\n").map(deviceText).join("\n");
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const copy = async () => {
    if (!diagnostics.text) return;
    try {
      await navigator.clipboard.writeText(report);
      setCopied(true);
      if (timerRef.current) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // Clipboard access can be denied in some WebViews; fail quietly.
    }
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Activity size={18} />}
          title={t("Diagnostics")}
          subtitle={t("A privacy-safe report of HID++ feature support and node discovery.")}
        />
        <Card>
          <div className="grid grid-cols-2 gap-3">
            <Metric label={t("Lines")} value={`${diagnostics.lines}`} />
            <Metric label={t("Characters")} value={`${report.length}`} />
          </div>
          <div className="mt-3 flex flex-col gap-2">
            <Button
              variant="ghost"
              icon={<RefreshCw size={15} />}
              onClick={() => void call(api.refreshDiagnostics())}
            >
              {t("Generate report")}
            </Button>
            <Button
              variant="ghost"
              icon={copied ? <Check size={15} /> : <Copy size={15} />}
              disabled={!diagnostics.text}
              onClick={() => void copy()}
            >
              {copied ? t("Copied") : t("Copy report")}
            </Button>
          </div>
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            {t("The report contains only device descriptors, feature IDs and counts. It never includes serial numbers or user data.")}
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-hidden px-8 py-6">
          <SectionTitle
            icon={<Activity size={18} />}
            title={t("Report")}
            subtitle={t("Raw output of the current session.")}
          />
          {diagnostics.text ? (
            <pre className="min-h-0 flex-1 overflow-auto rounded-2xl border border-line bg-[#080b12]/90 p-4 font-mono text-[11px] leading-relaxed text-inkMuted">
              {report}
            </pre>
          ) : (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Activity size={22} />}
                title={t("No report yet")}
                hint={t("Press Generate report to inspect the active session's HID++ features.")}
              />
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
