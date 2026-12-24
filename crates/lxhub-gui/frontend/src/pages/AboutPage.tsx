import { useLanguage } from "../i18n";
import { Heart, Info } from "lucide-react";

import { Card, LeftPanel, Page, SectionTitle, Stage } from "../components/ui";
import { useApp } from "../store";

export function AboutPage() {
  const { t } = useLanguage();
  const { state } = useApp();
  const info = state.bootstrap;

  const rows: Array<{ label: string; value: string; href?: string }> = [
    { label: t("Version"), value: info?.appVersion ?? "0.1.0" },
    { label: t("License"), value: info?.license ?? "GPL-3.0-or-later" },
    { label: t("Website"), value: info?.siteUrl ?? "https://lxhub.atomicmc.pl", href: info?.siteUrl ?? "https://lxhub.atomicmc.pl" },
    { label: t("Repository"), value: info?.repoUrl ?? "https://github.com/Atom-66/LX-Hub-Next", href: info?.repoUrl ?? "https://github.com/Atom-66/LX-Hub-Next" },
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
                {row.href ? (
                  <a
                    href={row.href}
                    target="_blank"
                    rel="noreferrer"
                    className="select-all break-all text-right font-mono text-xs text-accent hover:underline"
                  >
                    {row.value}
                  </a>
                ) : (
                  <span className="select-all break-all text-right font-mono text-xs text-ink">
                    {row.value}
                  </span>
                )}
              </div>
            ))}
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-5 px-10 py-10 text-center">
          <div className="grid h-20 w-20 place-items-center rounded-[28px] border border-accent/30 bg-accent/10 shadow-glow">
            <img src="/logo.svg" alt="LX-Hub-Next" className="h-12 w-auto" />
          </div>
          <div>
            <h1 className="text-2xl font-bold tracking-tight text-ink">
              {info?.appName ?? "LX-Hub-Next"}
            </h1>
            <p className="mt-1 font-mono text-xs text-inkFaint">
              v{info?.appVersion ?? "0.1.0"}
            </p>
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
