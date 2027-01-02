import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import {
  Check,
  Gauge,
  Keyboard,
  Lightbulb,
  Power,
  RefreshCw,
  Sparkles,
  Zap,
} from "lucide-react";
import type { ReactNode } from "react";

import { api } from "../api";
import { ColorWheel } from "../components/ColorWheel";
import { DeviceVisual } from "../components/DeviceVisual";
import type { ZoneSetting } from "../components/lighting";
import { supportedEffectsFor } from "../components/lighting";
import { rgbToCss, rgbToHex, scaleBrightness } from "../components/color";
import {
  DEFAULT_PER_KEY_COLOR,
  backlightDurationOptions,
  backlightModeIsAutomatic,
  formatBacklightDuration,
  perKeyColorByZone,
  perKeyColorFor,
  resolvePerKeyZone,
} from "../keyboardLighting";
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
import { useManualSave, useManualSaveController } from "../manualSave";
import { useApp } from "../store";
import type { Rgb } from "../types";

/** Row weights of a stylised keyboard so the visual scales with the layout. */
const MAIN_ROWS: number[][] = [
  [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2],
  [1.5, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.5],
  [1.8, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.2],
  [2.2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.8],
  [1.2, 1.2, 1.2, 6, 1.2, 1.2, 1.2, 1.2],
];
const NUMPAD_ROWS: number[][] = [
  [1, 1, 1, 1],
  [1, 1, 1, 1],
  [1, 1, 1, 1],
  [1, 1, 1, 1],
  [1, 2, 1],
];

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
      return <Gauge size={16} />;
  }
}

function KeyGrid({ rows, tint }: { rows: number[][]; tint: Rgb }) {
  return (
    <div className="flex flex-col gap-1.5">
      {rows.map((row, rowIndex) => (
        <div key={rowIndex} className="flex gap-1.5">
          {row.map((weight, keyIndex) => (
            <div
              key={keyIndex}
              style={{
                flexGrow: weight,
                flexBasis: 0,
                background: rgbToCss(tint, 0.16),
                borderColor: rgbToCss(tint, 0.55),
              }}
              className="h-7 rounded-md border"
            />
          ))}
        </div>
      ))}
    </div>
  );
}

function KeyboardVisual({ layout, color }: { layout: string; color: Rgb }) {
  const full = layout === "full";
  return (
    <div className="flex w-full max-w-[520px] gap-2 rounded-2xl border border-line bg-card/70 p-3 shadow-card">
      <div className="flex-1">
        <KeyGrid rows={MAIN_ROWS} tint={color} />
      </div>
      {full ? (
        <div className="w-[22%]">
          <KeyGrid rows={NUMPAD_ROWS} tint={color} />
        </div>
      ) : null}
    </div>
  );
}

export function KeyboardLighting() {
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
  const { state, dispatch, callOk } = useApp();
  const { saveActive } = useManualSaveController();
  const { device, ledZone, effect, color, brightness, breathingPeriod } = state;
  const keyboard = device?.keyboard;
  const perKeyZones = keyboard?.perKeyZones ?? [];
  const perKeyZonesKey = perKeyZones.join(",");
  const perKeyColorsKey = (keyboard?.perKeyColors ?? [])
    .map((entry) => `${entry.zone}:${entry.color.r},${entry.color.g},${entry.color.b}`)
    .join(";");
  const [brightnessDraft, setBrightnessDraft] = useState(0);
  const [mode, setMode] = useState<"zone" | "perKey">("zone");
  const [perKeyZone, setPerKeyZone] = useState(0);
  const [perKeyColor, setPerKeyColor] = useState<Rgb>({ ...DEFAULT_PER_KEY_COLOR });
  const [savedPerKeyColors, setSavedPerKeyColors] = useState<Record<number, Rgb>>({});
  const [savedBrightness, setSavedBrightness] = useState(0);
  const backlightSupported = Boolean(keyboard?.hasBacklight);
  const backlightSupportsAuto = Boolean(
    keyboard?.backlightSupportsAuto && keyboard?.backlightSupportsLevel,
  );
  const backlightSupportsLevel = Boolean(keyboard?.backlightSupportsLevel);
  const backlightSupportsPowerSave = Boolean(keyboard?.backlightSupportsPowerSave);
  const backlightSupportsDuration = Boolean(keyboard?.backlightSupportsDuration);
  const deviceBacklightAuto = backlightModeIsAutomatic(keyboard?.backlightMode ?? 0);
  const deviceBacklightPowerSave = keyboard?.backlightPowerSave ?? false;
  const deviceBacklightDuration = keyboard?.backlightDurationSeconds ?? 0;
  const [autoDraft, setAutoDraft] = useState(deviceBacklightAuto);
  const [powerSaveDraft, setPowerSaveDraft] = useState(deviceBacklightPowerSave);
  const [durationDraft, setDurationDraft] = useState(deviceBacklightDuration || 30);
  const [savedBacklight, setSavedBacklight] = useState({
    auto: deviceBacklightAuto,
    powerSave: deviceBacklightPowerSave,
    duration: deviceBacklightDuration || 30,
  });
  const [savedZone, setSavedZone] = useState({
    effect,
    color: { ...color },
    brightness,
    period: breathingPeriod,
  });

  const devicePath = device?.path;
  const deviceBrightness = keyboard?.brightness ?? 0;
  useEffect(() => {
    setBrightnessDraft(deviceBrightness);
    setSavedBrightness(deviceBrightness);
  }, [devicePath, deviceBrightness]);

  const backlightKey = `${keyboard?.backlightMode ?? 0}|${keyboard?.backlightPowerSave ?? false}|${keyboard?.backlightDurationSeconds ?? 0}`;
  useEffect(() => {
    const next = {
      auto: deviceBacklightAuto,
      powerSave: deviceBacklightPowerSave,
      duration: deviceBacklightDuration || 30,
    };
    setAutoDraft(next.auto);
    setPowerSaveDraft(next.powerSave);
    setDurationDraft(next.duration);
    setSavedBacklight(next);
    // Re-baseline when switching device or after the keyboard readback changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devicePath, backlightKey]);

  useEffect(() => {
    setSavedZone({ effect, color: { ...color }, brightness, period: breathingPeriod });
    // Re-baseline when switching device or zone only; edits stay dirty.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devicePath, ledZone]);

  useEffect(() => {
    const zones = keyboard?.perKeyZones ?? [];
    const entries = keyboard?.perKeyColors ?? [];
    setSavedPerKeyColors(perKeyColorByZone(entries));
    const zone = resolvePerKeyZone(zones);
    setPerKeyZone(zone ?? 0);
    setPerKeyColor(zone === null ? { ...DEFAULT_PER_KEY_COLOR } : perKeyColorFor(entries, zone));
    // Re-baseline only when the device, its reported zones or saved colours change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devicePath, perKeyZonesKey, perKeyColorsKey]);

  const zoneAvailable = Boolean(device && device.hasRgb && device.rgbZones > 0);
  const perKeySupported = Boolean(keyboard?.hasPerKeyRgb);
  const perKeyAvailable = perKeySupported && perKeyZones.length > 0;
  const effectiveMode =
    perKeySupported && (mode === "perKey" || !zoneAvailable) ? "perKey" : "zone";
  const zoneDirty =
    JSON.stringify({ effect, color, brightness, period: breathingPeriod }) !==
    JSON.stringify(savedZone);
  const savedPerKeyColor = savedPerKeyColors[perKeyZone] ?? DEFAULT_PER_KEY_COLOR;
  const perKeyDirty =
    perKeyAvailable && rgbToHex(perKeyColor) !== rgbToHex(savedPerKeyColor);
  const brightnessDirty = backlightSupportsLevel && brightnessDraft !== savedBrightness;
  const backlightDirty =
    backlightSupported &&
    ((backlightSupportsAuto && autoDraft !== savedBacklight.auto) ||
      (backlightSupportsPowerSave && powerSaveDraft !== savedBacklight.powerSave) ||
      (backlightSupportsDuration && durationDraft !== savedBacklight.duration));
  const dirty = brightnessDirty || backlightDirty || zoneDirty || perKeyDirty;

  const selectPerKeyZone = (zone: number) => {
    setPerKeyZone(zone);
    setPerKeyColor({ ...(savedPerKeyColors[zone] ?? DEFAULT_PER_KEY_COLOR) });
  };

  const discard = () => {
    setBrightnessDraft(savedBrightness);
    setAutoDraft(savedBacklight.auto);
    setPowerSaveDraft(savedBacklight.powerSave);
    setDurationDraft(savedBacklight.duration);
    setPerKeyColor({ ...savedPerKeyColor });
    dispatch({ type: "effect", payload: savedZone.effect });
    dispatch({ type: "color", payload: savedZone.color });
    dispatch({ type: "brightness", payload: savedZone.brightness });
    dispatch({ type: "breathingPeriod", payload: savedZone.period });
  };

  const save = async (): Promise<boolean> => {
    if (!device) return false;
    if (brightnessDirty) {
      if (!(await callOk(api.setKeyboardBrightness(brightnessDraft)))) return false;
      setSavedBrightness(brightnessDraft);
    }
    if (backlightDirty) {
      if (backlightSupportsAuto && autoDraft !== savedBacklight.auto) {
        if (!(await callOk(api.setKeyboardBacklightMode(autoDraft)))) return false;
      }
      if (backlightSupportsPowerSave && powerSaveDraft !== savedBacklight.powerSave) {
        if (!(await callOk(api.setKeyboardBacklightPowerSave(powerSaveDraft)))) return false;
      }
      if (backlightSupportsDuration && durationDraft !== savedBacklight.duration) {
        if (!(await callOk(api.setKeyboardBacklightDuration(durationDraft)))) return false;
      }
      setSavedBacklight({
        auto: autoDraft,
        powerSave: powerSaveDraft,
        duration: durationDraft,
      });
    }
    if (zoneDirty && zoneAvailable) {
      const period = effect >= 2 ? breathingPeriod : 0;
      if (
        !(await callOk(
          api.applyLighting(
            ledZone,
            effect,
            color.r,
            color.g,
            color.b,
            brightness,
            period,
          ),
        ))
      ) {
        return false;
      }
      setSavedZone({ effect, color: { ...color }, brightness, period: breathingPeriod });
    }
    if (perKeyDirty && perKeyAvailable) {
      const id = perKeyZone;
      if (
        !(await callOk(
          api.setPerKeyColor(id, perKeyColor.r, perKeyColor.g, perKeyColor.b),
        ))
      ) {
        return false;
      }
      setSavedPerKeyColors((previous) => ({
        ...previous,
        [id]: { ...perKeyColor },
      }));
    }
    return true;
  };
  useManualSave("keyboard-lighting", { dirty, save, discard, canSave: dirty });

  if (
    !device ||
    !device.connected ||
    !keyboard ||
    (!zoneAvailable && !perKeyAvailable && !backlightSupported)
  ) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Lightbulb size={22} />}
            title={t("No keyboard lighting")}
            hint={
              perKeySupported
                ? t("This keyboard did not report any per-key zones.")
                : t("This keyboard does not expose any controllable lighting.")
            }
          />
        </Stage>
      </Page>
    );
  }

  const zoneMode = effectiveMode === "zone" && zoneAvailable;
  const perKeyMode = effectiveMode === "perKey" && perKeyAvailable;
  const scaled = perKeyMode
    ? perKeyColor
    : zoneMode
      ? scaleBrightness(color, brightness)
      : scaleBrightness({ r: 34, g: 211, b: 238 }, brightnessDraft);
  const scaledCss = rgbToCss(scaled);
  const periodsUsed = zoneMode && effect >= 2;
  const animated = zoneMode && effect >= 2;
  const zoneOptions = Array.from({ length: Math.max(device.ledZones, 1) }, (_, index) => ({
    value: index,
    label: t("Zone {number}", { number: index + 1 }),
  }));
  const supportedEffects = supportedEffectsFor(device.lighting, ledZone);
  const visual = device.visual;
  const hasPhoto = visual.status !== "needs_asset" && !!visual.photoUrl;
  const previewZoneCount = Math.max(visual.zones.length, device.ledZones, device.rgbZones, 1);
  const offSetting: ZoneSetting = { effect: 0, color: { r: 0, g: 0, b: 0 }, brightness: 0, period: 4000 };
  const previewZones: ZoneSetting[] = Array.from({ length: previewZoneCount }, (_, index) => {
    if (perKeyMode) {
      return index === 0
        ? { effect: 1, color: perKeyColor, brightness: 100, period: 4000 }
        : offSetting;
    }
    if (!zoneMode) {
      return {
        effect: 1,
        color: { r: 34, g: 211, b: 238 },
        brightness: brightnessDraft,
        period: 4000,
      };
    }
    if (index !== ledZone) return offSetting;
    return { effect, color, brightness, period: breathingPeriod };
  });
  const modeOptions: Array<{ value: "zone" | "perKey"; label: string }> = [
    ...(zoneAvailable ? [{ value: "zone" as const, label: t("Zone") }] : []),
    { value: "perKey", label: t("Per-Key") },
  ];

  const commitBrightness = () => {};
  const apply = () => void saveActive();
  const perKeyLegacy = perKeyZones.includes(0);

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Keyboard size={18} />}
          title={t("Keyboard lighting")}
          subtitle={
            perKeyMode
              ? perKeyLegacy
                ? t("Whole-keyboard color written through HID++ 0x8080.")
                : t("Static per-key color written through HID++ 0x8081.")
              : t("Backlight brightness and per-zone RGB effects.")
          }
        />

        {perKeyAvailable ? (
          <Card>
            <SectionTitle icon={<Sparkles size={16} />} title={t("Mode")} />
            <Segmented<"zone" | "perKey">
              value={effectiveMode}
              options={modeOptions}
              onChange={setMode}
            />
          </Card>
        ) : null}

        {backlightSupported ? (
          <Card>
            <SectionTitle
              icon={<Gauge size={16} />}
              title={t("Backlight")}
              subtitle={t("Written to the keyboard through HID++ 0x1982.")}
            />
            {backlightSupportsLevel ? (
              <>
                <div className="flex items-center justify-between text-[11px] text-inkMuted">
                  <span>{t("Brightness")}</span>
                  <span className="font-mono text-inkFaint">{brightnessDraft}%</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={100}
                  step={1}
                  value={brightnessDraft}
                  aria-label={t("Keyboard brightness")}
                  onChange={(event) => setBrightnessDraft(Number(event.target.value))}
                  onPointerUp={commitBrightness}
                  onKeyUp={commitBrightness}
                  className="mt-1.5 w-full accent-accent"
                />
              </>
            ) : (
              <p className="text-[11px] leading-relaxed text-inkFaint">
                {t("This keyboard does not expose a software brightness level.")}
              </p>
            )}
            {backlightSupportsAuto ? (
              <div className="mt-4">
                <span className="text-[11px] text-inkMuted">{t("Backlight mode")}</span>
                <div className="mt-1.5">
                  <Segmented<"auto" | "manual">
                    value={autoDraft ? "auto" : "manual"}
                    options={[
                      { value: "auto", label: t("Auto") },
                      { value: "manual", label: t("Manual") },
                    ]}
                    onChange={(value) => setAutoDraft(value === "auto")}
                  />
                </div>
              </div>
            ) : null}
            {backlightSupportsPowerSave ? (
              <label className="mt-4 flex items-start justify-between gap-3 text-[11px] text-inkMuted">
                <span>
                  {t("Power saving")}
                  <span className="mt-0.5 block text-inkFaint">
                    {t("Turn the backlight off when the battery is low.")}
                  </span>
                </span>
                <input
                  type="checkbox"
                  checked={powerSaveDraft}
                  aria-label={t("Power saving")}
                  onChange={(event) => setPowerSaveDraft(event.target.checked)}
                  className="mt-0.5 h-4 w-4 accent-accent"
                />
              </label>
            ) : null}
            {backlightSupportsDuration ? (
              <label className="mt-4 flex flex-col gap-1 text-[11px] text-inkMuted">
                <span>{t("Backlight timer")}</span>
                <select
                  value={durationDraft}
                  aria-label={t("Backlight timer")}
                  onChange={(event) => setDurationDraft(Number(event.target.value))}
                  className="rounded-lg border border-line bg-panel/60 px-3 py-2 text-sm text-ink outline-none focus:border-accent"
                >
                  {backlightDurationOptions(savedBacklight.duration).map((seconds) => (
                    <option key={seconds} value={seconds}>
                      {formatBacklightDuration(seconds)}
                    </option>
                  ))}
                </select>
                <span className="text-[11px] leading-relaxed text-inkFaint">
                  {t("Turn the backlight off after this long without typing.")}
                </span>
              </label>
            ) : null}
            <p className="mt-4 text-[11px] leading-relaxed text-inkFaint">
              {t("Backlight changes are stored on the keyboard.")}
            </p>
          </Card>
        ) : null}

        {zoneMode ? (
          <Card>
            <SectionTitle icon={<Sparkles size={16} />} title={t("Zone")} />
            <Segmented<number>
              value={ledZone}
              options={zoneOptions}
              onChange={(value) => dispatch({ type: "ledZone", payload: value })}
            />
          </Card>
        ) : null}

        {zoneMode ? (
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
        ) : null}

        {zoneMode ? (
          <Card>
            <SectionTitle icon={<Lightbulb size={16} />} title={t("Color")} />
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
            <div className="mt-4">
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
              <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
                {device.hasBrightnessControl
                  ? t("Brightness is applied through the hardware HID++ 0x8040 BrightnessControl.")
                  : t("Brightness scales the RGB colour; HID++ exposes no separate brightness control.")}
              </p>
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
          </Card>
        ) : null}

        {perKeyMode ? (
          <Card>
            <SectionTitle
              icon={<Lightbulb size={16} />}
              title={t("Per-key RGB")}
              subtitle={
                perKeyLegacy
                  ? t("Older keyboard: whole-keyboard color streamed through HID++ 0x8080.")
                  : t("Zones reported by the device through HID++ 0x8081.")
              }
            />
            <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
              <span>{t("Per-key zone")}</span>
              <select
                value={perKeyZone}
                aria-label={t("Per-key zone")}
                onChange={(event) => selectPerKeyZone(Number(event.target.value))}
                className="rounded-lg border border-line bg-panel/60 px-3 py-2 font-mono text-sm text-ink outline-none focus:border-accent"
              >
                {perKeyZones.map((zone) => (
                  <option key={zone} value={zone}>
                    {zone === 0 ? t("All keys") : t("Key {id}", { id: zone })}
                  </option>
                ))}
              </select>
              <span className="mt-1 text-[11px] leading-relaxed text-inkFaint">
                {perKeyLegacy
                  ? t("This keyboard exposes the legacy 0x8080 whole-keyboard path.")
                  : t("Only zones actually reported by the keyboard are listed.")}
              </span>
            </label>
            <div className="mt-4">
              <span className="text-[11px] text-inkMuted">{t("Color")}</span>
              <ColorWheel color={perKeyColor} onChange={setPerKeyColor} />
            </div>
            <div className="mt-4 grid grid-cols-4 gap-2">
              {PRESETS.map((preset) => {
                const selected = rgbToHex(preset.color) === rgbToHex(perKeyColor);
                return (
                  <button
                    key={preset.label}
                    type="button"
                    title={preset.label}
                    onClick={() => setPerKeyColor(preset.color)}
                    className={cn(
                      "h-8 rounded-lg border-2 transition-transform hover:scale-105",
                      selected ? "border-white" : "border-white/10",
                    )}
                    style={{ background: rgbToCss(preset.color) }}
                  />
                );
              })}
            </div>
          </Card>
        ) : null}
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-8">
          {hasPhoto ? (
            <div className="flex h-[clamp(170px,34vh,340px)] w-full max-w-full items-center justify-center">
              <DeviceVisual
                visual={visual}
                zones={previewZones}
                selectedZone={zoneMode ? Math.min(ledZone, previewZones.length - 1) : 0}
                onSelectZone={
                  zoneMode
                    ? (zone) => dispatch({ type: "ledZone", payload: zone })
                    : undefined
                }
                highlightSelected={zoneMode}
                alt={t("Keyboard lighting")}
                missingTitle={t("Lighting preview unavailable")}
                className="h-full max-w-full"
              />
            </div>
          ) : (
            <div className="relative grid w-full place-items-center">
              <div
                className={cn(
                  "pointer-events-none absolute h-[360px] w-[460px] rounded-full blur-3xl transition-colors",
                  animated && "animate-glow-pulse",
                )}
                style={{
                  background:
                    zoneMode && effect === 0 ? "transparent" : rgbToCss(scaled, 0.26),
                }}
              />
              <KeyboardVisual
                layout={keyboard.layout}
                color={zoneMode && effect === 0 ? { r: 42, g: 52, b: 70 } : scaled}
              />
            </div>
          )}
          <div className="flex items-center gap-3 rounded-2xl border border-line bg-card/80 px-5 py-3">
            <span
              className="h-4 w-4 rounded-full border border-white/20"
              style={{ background: scaledCss }}
            />
            <span className="text-sm font-medium text-ink">
              {keyboard.layout === "full" ? t("Full-size") : t("Tenkeyless")}
            </span>
            <span className="font-mono text-xs text-inkFaint">
              {perKeyMode ? t("Per-key RGB") : zoneMode ? t("Zone RGB") : t("Backlight")}
            </span>
          </div>
        </div>
      </Stage>
    </Page>
  );
}
