import { useLanguage } from "../i18n";
import { Activity, Check, Lightbulb, Power, RefreshCw, Sparkles, Zap } from "lucide-react";
import type { ReactNode } from "react";

import { api } from "../api";
import { ColorWheel } from "../components/ColorWheel";
import { rgbToCss, rgbToHex, scaleBrightness } from "../components/color";
import { MouseSvg } from "../components/MouseSvg";
import {
  Button,
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Page,
  SectionTitle,
  Segmented,
  Stage,
} from "../components/ui";
import { isKeyboardCategory } from "../navigation";
import { useApp } from "../store";
import type { Rgb } from "../types";
import { KeyboardLighting } from "./KeyboardLighting";

function effectIcon(kind: number): ReactNode {
  switch (kind) {
    case 0:
      return <Power size={16} />;
    case 1:
      return <Zap size={16} />;
    case 2:
      return <Sparkles size={16} />;
    case 3:
      return <RefreshCw size={16} />;
    default:
      return <Activity size={16} />;
  }
}

export function LightingPage() {
  const { t, language } = useLanguage();
  const EFFECTS: Array<{ kind: number; label: string }> = [
    { kind: 0, label: t("Off") },
    { kind: 1, label: t("Static") },
    { kind: 2, label: t("Breathing") },
    { kind: 3, label: t("Cycle") },
    { kind: 4, label: t("Wave") },
  ];
  const PRESETS: Array<{ label: string; color: Rgb }> = [
    { label: t("Cyan"), color: { r: 34, g: 211, b: 238 } },
    { label: t("Blue"), color: { r: 59, g: 130, b: 246 } },
    { label: t("Violet"), color: { r: 139, g: 92, b: 246 } },
    { label: t("Magenta"), color: { r: 236, g: 72, b: 153 } },
    { label: t("Red"), color: { r: 239, g: 68, b: 68 } },
    { label: t("Amber"), color: { r: 245, g: 158, b: 11 } },
    { label: t("Green"), color: { r: 34, g: 197, b: 94 } },
    { label: t("White"), color: { r: 241, g: 245, b: 249 } },
  ];
  const { state, dispatch, call } = useApp();
  const { device, ledZone, effect, color, brightness, breathingPeriod } = state;

  if (isKeyboardCategory(device)) {
    return <KeyboardLighting />;
  }

  if (!device || !device.connected || !device.hasRgb || device.rgbZones === 0) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Lightbulb size={22} />}
            title={t("No RGB lighting")}
            hint={t("This device does not expose any controllable lighting zones.")}
          />
        </Stage>
      </Page>
    );
  }

  const scaled = scaleBrightness(color, brightness);
  const scaledHex = rgbToHex(scaled);
  const scaledCss = rgbToCss(scaled);
  const periodsUsed = effect >= 2;
  const animated = effect >= 2;
  const zoneOptions = Array.from({ length: device.ledZones }, (_, index) => ({
    value: index,
    label: t("Zone {number}", { number: index + 1 }),
  }));

  const apply = () => {
    const period = periodsUsed ? breathingPeriod : 0;
    void call(
      api.applyLighting(ledZone, effect, scaled.r, scaled.g, scaled.b, period),
    );
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Lightbulb size={18} />}
          title={t("Lighting")}
          subtitle={t("Per-zone RGB effects written straight to the device.")}
        />

        <Card>
          <SectionTitle icon={<Sparkles size={16} />} title={t("Zone")} />
          <Segmented<number>
            value={ledZone}
            options={zoneOptions}
            onChange={(value) => dispatch({ type: "ledZone", payload: value })}
          />
        </Card>

        <Card>
          <SectionTitle icon={<Zap size={16} />} title={t("Effect")} />
          <div className="grid grid-cols-2 gap-1.5">
            {EFFECTS.map((entry) => {
              const active = entry.kind === effect;
              return (
                <button
                  key={entry.kind}
                  type="button"
                  onClick={() => dispatch({ type: "effect", payload: entry.kind })}
                  className={cn(
                    "flex items-center gap-2 rounded-xl border px-3 py-2 text-xs font-semibold transition-colors",
                    active
                      ? "border-accent/70 bg-accent/15 text-accent"
                      : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                  )}
                >
                  {effectIcon(entry.kind)}
                  {entry.label}
                </button>
              );
            })}
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Lightbulb size={16} />}
            title={t("Color")}
            subtitle={t("Pick a hue, then dial in saturation and value.")}
          />
          <ColorWheel
            color={color}
            onChange={(next) => dispatch({ type: "color", payload: next })}
          />
          <div className="mt-4 grid grid-cols-4 gap-2">
            {PRESETS.map((preset) => {
              const selected = rgbToHex(preset.color) === rgbToHex(color);
              return (
                <button
                  key={preset.label}
                  type="button"
                  title={preset.label}
                  onClick={() => dispatch({ type: "color", payload: preset.color })}
                  className={cn(
                    "h-8 rounded-lg border-2 transition-transform hover:scale-105",
                    selected ? "border-white" : "border-white/10",
                  )}
                  style={{ background: rgbToCss(preset.color) }}
                />
              );
            })}
          </div>

          <div className="mt-5">
            <div className="flex items-center justify-between text-[11px] text-inkMuted">
              <span>{t("Brightness")}</span>
              <span className="font-mono text-inkFaint">{brightness}%</span>
            </div>
            <input
              type="range"
              min={0}
              max={100}
              value={brightness}
              aria-label={t("Brightness")}
              onChange={(event) =>
                dispatch({ type: "brightness", payload: Number(event.target.value) })
              }
              className="mt-1.5 w-full accent-accent"
            />
          </div>

          {periodsUsed ? (
            <div className="mt-4">
              <div className="flex items-center justify-between text-[11px] text-inkMuted">
                <span>{t("Period")}</span>
                <span className="font-mono text-inkFaint">
                  {(breathingPeriod / 1000).toLocaleString(language, { minimumFractionDigits: 1, maximumFractionDigits: 1 })} s
                </span>
              </div>
              <input
                type="range"
                min={500}
                max={8000}
                step={100}
                value={breathingPeriod}
                aria-label={t("Period")}
                onChange={(event) =>
                  dispatch({
                    type: "breathingPeriod",
                    payload: Number(event.target.value),
                  })
                }
                className="mt-1.5 w-full accent-accent"
              />
            </div>
          ) : null}

          <Button
            variant="primary"
            className="mt-5 w-full"
            icon={<Check size={16} />}
            onClick={apply}
          >
            {t("Apply to zone {number}", { number: ledZone + 1 })}
          </Button>
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            {t("Brightness is applied by scaling the RGB color; HID++ on this device exposes no standalone brightness control.")}
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-8">
          <div className="relative grid place-items-center">
            <div
              className={cn(
                "pointer-events-none absolute h-[420px] w-[420px] rounded-full blur-3xl transition-colors",
                animated && "animate-glow-pulse",
              )}
              style={{
                background: effect === 0 ? "transparent" : rgbToCss(scaled, 0.32),
              }}
            />
            <MouseSvg
              spots={device.spots}
              buttons={device.buttons}
              selected={0}
              onSelect={() => {}}
              showHotspots={false}
              photoUrl={device.photoUrl}
              tint={effect === 0 ? "#2a3446" : scaledCss}
              className="relative h-[clamp(240px,50vh,400px)] w-auto max-w-full"
            />
          </div>
          <div className="flex items-center gap-3 rounded-2xl border border-line bg-card/80 px-5 py-3">
            <span
              className={cn(
                "h-4 w-4 rounded-full border border-white/20",
                animated && "animate-glow-pulse",
              )}
              style={{ background: scaledCss }}
            />
            <span className="text-sm font-medium text-ink">
              {EFFECTS.find((entry) => entry.kind === effect)?.label ?? t("Off")}
            </span>
            <span className="font-mono text-xs text-inkFaint">{scaledHex}</span>
          </div>
        </div>
      </Stage>
    </Page>
  );
}
