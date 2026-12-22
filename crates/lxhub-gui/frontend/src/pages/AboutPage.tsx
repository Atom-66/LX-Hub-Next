import { useLanguage } from "../i18n";
import { Cpu, Heart, Info, ShieldCheck } from "lucide-react";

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
                <span className="select-all font-mono text-xs text-ink">{row.value}</span>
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
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-10 py-10 text-center">
          <div className="grid h-20 w-20 place-items-center rounded-[28px] border border-accent/30 bg-accent/10 shadow-glow">
            <img src="/logo.svg" alt="LX-Hub-Next" className="h-12 w-auto" />
          </div>
          <div>
            <h1 className="text-3xl font-bold tracking-tight text-ink">
              {info?.appName ?? "LX-Hub-Next"}
            </h1>
            <p className="mt-1 font-mono text-xs text-inkFaint">
              v{info?.appVersion ?? "0.1.0"} · {info?.appId ?? "pl.atomicmc.lxhub"}
            </p>
          </div>
          <div className="grid w-full max-w-md grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="rounded-2xl border border-line bg-card/80 px-4 py-3 text-left">
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                {t("Website")}
              </div>
              <div className="mt-1 select-all break-all font-mono text-xs text-accent">
                {info?.siteUrl ?? "https://lxhub.atomicmc.pl"}
              </div>
            </div>
            <div className="rounded-2xl border border-line bg-card/80 px-4 py-3 text-left">
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                {t("Repository")}
              </div>
              <div className="mt-1 select-all break-all font-mono text-xs text-accent">
                {info?.repoUrl ?? "https://github.com/Atom-66/LX-Hub-Next"}
              </div>
            </div>
          </div>
          <p className="flex items-center gap-1.5 text-xs text-inkFaint">
            <Heart size={13} /> {t("Built for Logitech HID++ hardware in Rust + Tauri v2.")}
          </p>
          <p className="flex items-center gap-1.5 text-xs text-inkFaint">
            <Cpu size={13} /> {t("Clean-room, hardware-agnostic capability probing.")}
          </p>
        </div>
      </Stage>
    </Page>
  );
}
