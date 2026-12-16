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
  const { state, call } = useApp();
  const { diagnostics } = state;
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
      await navigator.clipboard.writeText(diagnostics.text);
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
          title="Diagnostics"
          subtitle="A privacy-safe report of HID++ feature support and node discovery."
        />
        <Card>
          <div className="grid grid-cols-2 gap-3">
            <Metric label="Lines" value={`${diagnostics.lines}`} />
            <Metric label="Characters" value={`${diagnostics.text.length}`} />
          </div>
          <div className="mt-3 flex flex-col gap-2">
            <Button
              variant="ghost"
              icon={<RefreshCw size={15} />}
              onClick={() => void call(api.refreshDiagnostics())}
            >
              Generate report
            </Button>
            <Button
              variant="ghost"
              icon={copied ? <Check size={15} /> : <Copy size={15} />}
              disabled={!diagnostics.text}
              onClick={() => void copy()}
            >
              {copied ? "Copied" : "Copy report"}
            </Button>
          </div>
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            The report contains only device descriptors, feature IDs and counts. It never
            includes serial numbers or user data.
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-hidden px-8 py-6">
          <SectionTitle
            icon={<Activity size={18} />}
            title="Report"
            subtitle="Raw output of the current session."
          />
          {diagnostics.text ? (
            <pre className="min-h-0 flex-1 overflow-auto rounded-2xl border border-line bg-[#080b12]/90 p-4 font-mono text-[11px] leading-relaxed text-inkMuted">
              {diagnostics.text}
            </pre>
          ) : (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Activity size={22} />}
                title="No report yet"
                hint="Press Generate report to inspect the active session's HID++ features."
              />
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
