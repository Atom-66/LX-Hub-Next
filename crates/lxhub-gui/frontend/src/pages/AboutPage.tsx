import { useLanguage } from "../i18n";
import { Heart, Info, ShieldCheck } from "lucide-react";

import { Card, LeftPanel, Page, SectionTitle, Stage } from "../components/ui";
import { UpdateChecker } from "../components/UpdateChecker";
import { useApp } from "../store";

export function AboutPage() {
  const { t } = useLanguage();
  const { state } = useApp();
  const info = state.bootstrap;

  const rows: Array<{ label: string; value: string }> = [
    { label: t("Application"), value: info?.appName ?? "LX-Hub-Next" },
    { label: t("Version"), value: info?.appVersion ?? "0.1.0" },
    { label: t("App ID"), value: info?.appId ?? "pl.atomicmc.lxhub" },
    { label: t("Maintainer"), value: info?.maintainer ?? "ATOM (Atom-66)" },
    { label: t("License"), value: info?.license ?? "GPL-3.0-or-later" },
    { label: t("Website"), value: info?.siteUrl ?? "https://lxhub.atomicmc.pl" },
    { label: t("Repository"), value: info?.repoUrl ?? "https://github.com/Atom-66/LX-Hub-Next" },
  ];

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Info size={18} />}
          title={t("About")}
          subtitle={t("Brand, licensing and project links.")}
        />
        <Card>
          <div className="flex flex-col gap-3">
            {rows.map((row) => (
              <div key={row.label} className="flex items-center justify-between gap-3">
                <span className="text-[11px] uppercase tracking-widest text-inkFaint">
                  {row.label}
                </span>
                <span className="select-all break-all text-right font-mono text-xs text-ink">
                  {row.value}
                </span>
              </div>
            ))}
          </div>
        </Card>
        <UpdateChecker />
        <Card>
          <SectionTitle icon={<ShieldCheck size={16} />} title={t("Clean-room")} />
          <p className="text-[11px] leading-relaxed text-inkMuted">
            {t("Every line of LX-Hub-Next is written from scratch. Public HID++ 2.0/4.2 wire-format notes, USB VID/PID tables and onboard-memory layouts are used only for interoperability.")}
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-5 px-10 py-10 text-center">
          <div className="grid h-20 w-20 place-items-center rounded-[28px] border border-accent/30 bg-accent/10 shadow-glow">
            <img src="/logo.svg" alt="LX-Hub-Next" className="h-12 w-auto" />
          </div>
          <p className="flex items-center gap-1.5 text-sm text-inkMuted">
            <Heart size={14} /> {t("Built for Logitech HID++ hardware in Rust + Tauri v2.")}
          </p>
          <p className="max-w-md text-xs leading-relaxed text-inkFaint">
            {t("Clean-room, hardware-agnostic capability probing.")}
          </p>
        </div>
      </Stage>
    </Page>
  );
}
