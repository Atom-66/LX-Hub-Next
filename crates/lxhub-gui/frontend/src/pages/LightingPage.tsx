import { useLanguage } from "../i18n";
import { Activity, Lightbulb, Power, RefreshCw, Sparkles, Zap } from "lucide-react";
import type { ReactNode } from "react";

import { api } from "../api";
import { ColorWheel } from "../components/ColorWheel";
import { rgbToCss, rgbToHex, scaleBrightness } from "../components/color";
import { DeviceVisual, VisualPlaceholder } from "../components/DeviceVisual";
import {
  defaultZoneSettings,
  supportedEffectsFor,
} from "../components/lighting";
import {
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Page,
  SectionTitle,
  Stage,
} from "../components/ui";
import { isKeyboardCategory } from "../navigation";
import { useManualSave } from "../manualSave";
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
  const { state } = useApp();
  if (isKeyboardCategory(state.device)) {
    return <KeyboardLighting />;
  }
  return <MouseLightingPage />;
}

function MouseLightingPage() {
  const { t, language, deviceText } = useLanguage();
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
  const { state, dispatch, callOk } = useApp();
  const {
    device,
    ledZone,
    effect,
    color,
    brightness,
    breathingPeriod,
    zoneSettings,
    savedZoneSettings,
  } = state;

  const zoneCount = Math.max(1, device?.ledZones ?? 1);
  const settings =
    zoneSettings.length === zoneCount ? zoneSettings : defaultZoneSettings(zoneCount);
  const baseline =
    savedZoneSettings.length === zoneCount
      ? savedZoneSettings
      : defaultZoneSettings(zoneCount);
  const deviceSupportsRgb = Boolean(
    device?.connected && device.hasRgb && device.rgbZones > 0,
  );
  const dirty =
    deviceSupportsRgb && JSON.stringify(settings) !== JSON.stringify(baseline);
  const discard = () => dispatch({ type: "zoneSettings", payload: baseline });
  const save = async (): Promise<boolean> => {
    if (!deviceSupportsRgb) return false;
    for (let index = 0; index < settings.length; index += 1) {
      const setting = settings[index];
      if (!setting) continue;
      const supported = supportedEffectsFor(device?.lighting, index);
      if (!supported.includes(setting.effect)) continue;
      const ok = await callOk(
        api.applyLighting(
          index,
          setting.effect,
          setting.color.r,
          setting.color.g,
          setting.color.b,
          setting.brightness,
          setting.period,
        ),
      );
      if (!ok) return false;
    }
    dispatch({
      type: "zoneBaseline",
      payload: settings.map((entry) => ({
        ...entry,
        color: { ...entry.color },
      })),
    });
    return true;
  };
  useManualSave("lighting", { dirty, save, discard, canSave: dirty });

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

  const selected = Math.min(ledZone, zoneCount - 1);
  const selectedSetting = settings[selected];
  const supportedEffects = supportedEffectsFor(device?.lighting, selected);
  const scaled = scaleBrightness(color, brightness);
  const scaledHex = rgbToHex(scaled);
  const scaledCss = rgbToCss(scaled);
  const periodsUsed = effect >= 2;
  const visual = device.visual;
  const hasVisual = visual.status !== "needs_asset" && !!visual.photoUrl;
  const hasMasks = hasVisual && visual.zones.length > 0;
  const missingTitle = t("Lighting preview unavailable");
  const missingHint = visual.reason
    ? deviceText(visual.reason)
    : t("No licensed photo and RGB zone masks are bundled for this model yet.");

  const zoneName = (index: number) => {
    const label = visual.zones.find((zone) => zone.zone === index)?.name;
    return label ? deviceText(label) : t("Zone {number}", { number: index + 1 });
  };

  const copySelectedToAll = () => {
    const chosen = settings[selected];
    if (!chosen) return;
    dispatch({
      type: "zoneSettings",
      payload: settings.map(() => ({ ...chosen, color: { ...chosen.color } })),
    });
  };

  const stage = hasVisual ? (
    <div className="flex h-[clamp(300px,56vh,480px)] w-full max-w-full items-center justify-center">
      <DeviceVisual
        visual={visual}
        zones={settings}
        selectedZone={selected}
        onSelectZone={(zone) => dispatch({ type: "ledZone", payload: zone })}
        alt={t("Lighting preview")}
        missingTitle={missingTitle}
        missingHint={missingHint}
        className="h-full"
      />
    </div>
  ) : (
    <VisualPlaceholder title={missingTitle} hint={missingHint} />
  );

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Lightbulb size={18} />}
          title={t("Lighting")}
          subtitle={t("Per-zone RGB effects written straight to the device.")}
        />

        <Card>
          <SectionTitle
            icon={<Sparkles size={16} />}
            title={t("Zone")}
            right={
              zoneCount > 1 ? (
                <button
                  type="button"
                  onClick={copySelectedToAll}
                  className="rounded-lg border border-line px-2 py-1 text-[11px] font-semibold text-accent transition-colors hover:border-accent/60 hover:bg-accent/10"
                >
                  {t("Apply to all zones")}
                </button>
              ) : undefined
            }
          />
          <div className={cn("grid gap-1", zoneCount > 4 ? "grid-cols-8" : zoneCount > 2 ? "grid-cols-4" : "grid-cols-2")}>
            {Array.from({ length: zoneCount }, (_, index) => {
              const active = index === selected;
              const zone = settings[index];
              return (
                <button
                  key={index}
                  type="button"
                  title={zoneName(index)}
                  aria-label={zoneName(index)}
                  onClick={() => dispatch({ type: "ledZone", payload: index })}
                  className={cn(
                    "flex items-center justify-center gap-1 rounded-lg border py-1.5 text-[11px] font-semibold transition-colors",
                    active
                      ? "border-accent/70 bg-accent/15 text-accent"
                      : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                  )}
                >
                  <span
                    className="h-2.5 w-2.5 shrink-0 rounded-full border border-white/20"
                    style={{
                      background:
                        zone && zone.effect !== 0
                          ? rgbToCss(scaleBrightness(zone.color, zone.brightness))
                          : "#232e40",
                    }}
                  />
                  {zoneCount > 4 ? index + 1 : <span className="truncate">{zoneName(index)}</span>}
                </button>
              );
            })}
          </div>
        </Card>

        <Card>
          <SectionTitle icon={<Zap size={16} />} title={t("Effect")} />
          <div className="grid grid-cols-2 gap-1.5">
            {EFFECTS.map((entry) => {
              const active = entry.kind === effect;
              const available = supportedEffects.includes(entry.kind);
              return (
                <button
                  key={entry.kind}
                  type="button"
                  disabled={!available}
                  title={available ? undefined : t("Not supported by this zone")}
                  onClick={() => dispatch({ type: "effect", payload: entry.kind })}
                  className={cn(
                    "flex items-center gap-2 rounded-xl border px-3 py-2 text-xs font-semibold transition-colors",
                    active
                      ? "border-accent/70 bg-accent/15 text-accent"
                      : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                    !available && "cursor-not-allowed opacity-35 hover:border-line hover:text-inkMuted",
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
          <div className="mt-2 grid grid-cols-4 gap-2">
            {PRESETS.map((preset) => {
              const selectedPreset = rgbToHex(preset.color) === rgbToHex(color);
              return (
                <button
                  key={preset.label}
                  type="button"
                  title={preset.label}
                  onClick={() => dispatch({ type: "color", payload: preset.color })}
                  className={cn(
                    "h-7 rounded-lg border-2 transition-transform hover:scale-105",
                    selectedPreset ? "border-white" : "border-white/10",
                  )}
                  style={{ background: rgbToCss(preset.color) }}
                />
              );
            })}
          </div>

          <div className="mt-3">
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

        </Card>
        <div className="sticky bottom-0 z-10 -mx-1 mt-auto space-y-2 rounded-xl bg-panel/95 px-1 pb-2 pt-3 shadow-[0_-20px_24px_-14px_rgba(7,10,16,0.95)] backdrop-blur">
          <p className="text-[11px] leading-relaxed text-inkFaint">
            {device.hasBrightnessControl
              ? t("Brightness is applied through the hardware HID++ 0x8040 BrightnessControl.")
              : t("Brightness scales the RGB colour; HID++ exposes no separate brightness control.")}
          </p>
        </div>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-5 px-8 py-6">
          {stage}
          <div className="flex items-center gap-3 rounded-2xl border border-line bg-card/80 px-5 py-3">
            <span
              className={cn(
                "h-4 w-4 rounded-full border border-white/20",
                !!selectedSetting && selectedSetting.effect >= 2 && "animate-glow-pulse",
              )}
              style={{ background: scaledCss }}
            />
            <span className="text-sm font-medium text-ink">{zoneName(selected)}</span>
            <span className="text-inkFaint">·</span>
            <span className="text-sm font-medium text-ink">
              {EFFECTS.find((entry) => entry.kind === effect)?.label ?? t("Off")}
            </span>
            <span className="font-mono text-xs text-inkFaint">{scaledHex}</span>
          </div>
          {hasVisual && hasMasks ? (
            <p className="text-[11px] text-inkFaint">
              {t("Click a highlighted light zone on the device to select it.")}
            </p>
          ) : null}
          {hasVisual && !hasMasks ? (
            <p className="max-w-sm text-center text-[11px] leading-relaxed text-inkFaint">
              {t("A licensed photo is bundled for this model, but its RGB masks still need verification; lighting controls apply to the device without an overlay.")}
            </p>
          ) : null}
        </div>
      </Stage>
    </Page>
  );
}
