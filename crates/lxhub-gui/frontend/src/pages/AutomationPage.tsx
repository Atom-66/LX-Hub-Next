import { useEffect, useState } from "react";
import {
  Activity,
  Gamepad2,
  Gauge,
  Lightbulb,
  ListTree,
  Monitor,
  Pencil,
  Plus,
  Power,
  Radio,
  Sparkles,
  Trash2,
  Volume2,
  Workflow,
  Zap,
  type LucideIcon,
} from "lucide-react";

import { api } from "../api";
import {
  Button,
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Page,
  Pill,
  SectionTitle,
  Stage,
  Switch,
} from "../components/ui";
import { useLanguage } from "../i18n";
import { useManualSave, useManualSaveController } from "../manualSave";
import { supportsLiveLighting } from "../navigation";
import { useApp } from "../store";
import type {
  AutomationRuleView,
  LiveLightingMode,
  RuleDraft,
} from "../types";

const INPUT_CLASS =
  "w-full rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60 disabled:cursor-not-allowed disabled:opacity-50";

const MODE_ICONS: Record<LiveLightingMode, LucideIcon> = {
  off: Power,
  screen: Monitor,
  audio: Volume2,
  wave: Zap,
  dpi: Gauge,
  game: Gamepad2,
};

interface DraftState {
  id: string;
  name: string;
  enabled: boolean;
  process: string;
  windowTitle: string;
  steamAppId: string;
  target: "profile" | "lighting";
  profileSlot: number;
  lightingMode: LiveLightingMode;
}

function emptyDraft(): DraftState {
  return {
    id: "",
    name: "",
    enabled: true,
    process: "",
    windowTitle: "",
    steamAppId: "",
    target: "profile",
    profileSlot: 0,
    lightingMode: "game",
  };
}

function ruleToDraft(rule: AutomationRuleView, enabled = rule.enabled): DraftState {
  return {
    id: rule.id,
    name: rule.name,
    enabled,
    process: rule.process ?? "",
    windowTitle: rule.windowTitle ?? "",
    steamAppId: rule.steamAppId == null ? "" : String(rule.steamAppId),
    target: rule.target === "lighting" ? "lighting" : "profile",
    profileSlot: rule.profileSlot ?? 0,
    lightingMode: rule.lightingMode ?? "game",
  };
}

function draftToRule(draft: DraftState, steamAppId: number | null): RuleDraft {
  return {
    id: draft.id,
    name: draft.name.trim(),
    enabled: draft.enabled,
    process: draft.process.trim() || null,
    windowTitle: draft.windowTitle.trim() || null,
    steamAppId,
    target: draft.target,
    profileSlot: draft.target === "profile" ? draft.profileSlot : null,
    lightingMode: draft.target === "lighting" ? draft.lightingMode : null,
  };
}

export function AutomationPage() {
  const { t, deviceText } = useLanguage();
  const { state, call, callOk } = useApp();
  const { saveActive } = useManualSaveController();
  const { automation, device } = state;
  const [draft, setDraft] = useState<DraftState>(emptyDraft);
  const [ruleBaseline, setRuleBaseline] = useState(() => JSON.stringify(emptyDraft()));
  const [enabledDraft, setEnabledDraft] = useState(false);
  const [lightingDraft, setLightingDraft] = useState<LiveLightingMode>("off");
  const [gsiDraft, setGsiDraft] = useState(false);

  useEffect(() => {
    if (!automation) return;
    setEnabledDraft(automation.enabled);
    setLightingDraft(automation.liveLighting);
    setGsiDraft(automation.gsi.enabled);
  }, [automation?.enabled, automation?.liveLighting, automation?.gsi.enabled]);

  const supportsRgb = supportsLiveLighting(device);
  const profileSlotCount =
    device?.connected && device.hasOnboardProfiles && device.maxProfiles > 0
      ? device.maxProfiles
      : 5;
  const steamParsed =
    draft.steamAppId.trim() === "" ? null : Number(draft.steamAppId);
  const steamValid =
    steamParsed === null ||
    (Number.isInteger(steamParsed) && steamParsed > 0);
  const hasTrigger =
    draft.process.trim().length > 0 ||
    draft.windowTitle.trim().length > 0 ||
    steamParsed !== null;
  const canSave = hasTrigger && steamValid && automation !== null;

  const modes: Array<{ mode: LiveLightingMode; label: string }> = [
    { mode: "off", label: t("Off") },
    { mode: "screen", label: t("Screen") },
    { mode: "audio", label: t("Audio") },
    { mode: "wave", label: t("Wave") },
    { mode: "dpi", label: t("DPI") },
    { mode: "game", label: t("Game") },
  ];

  const modeLabel = (mode: LiveLightingMode) =>
    modes.find((entry) => entry.mode === mode)?.label ?? mode;

  const ruleFormDirty = JSON.stringify(draft) !== ruleBaseline;
  const dirty =
    Boolean(automation) &&
    (enabledDraft !== automation?.enabled ||
      (supportsRgb && lightingDraft !== automation?.liveLighting) ||
      gsiDraft !== automation?.gsi.enabled ||
      ruleFormDirty);

  const resetRuleForm = (baseline?: DraftState) => {
    const next = baseline ?? emptyDraft();
    setDraft(next);
    setRuleBaseline(JSON.stringify(next));
  };

  const submitRule = async (): Promise<boolean> => {
    if (!canSave) return false;
    const ok = await callOk(api.saveRule(draftToRule(draft, steamParsed)));
    if (ok) resetRuleForm();
    return ok;
  };

  useManualSave("automation", {
    dirty,
    canSave: dirty && (!ruleFormDirty || canSave),
    save: async () => {
      if (!automation) return false;
      if (enabledDraft !== automation.enabled) {
        if (!(await callOk(api.setAutomationEnabled(enabledDraft)))) return false;
      }
      if (supportsRgb && lightingDraft !== automation.liveLighting) {
        if (!(await callOk(api.setLiveLightingMode(lightingDraft)))) return false;
      }
      if (gsiDraft !== automation.gsi.enabled) {
        if (!(await callOk(api.setGsiEnabled(gsiDraft)))) return false;
      }
      if (ruleFormDirty) {
        if (!(await submitRule())) return false;
      }
      return true;
    },
    discard: () => {
      if (automation) {
        setEnabledDraft(automation.enabled);
        setLightingDraft(automation.liveLighting);
        setGsiDraft(automation.gsi.enabled);
      }
      resetRuleForm();
    },
  });

  const toggleRule = (rule: AutomationRuleView, enabled: boolean) => {
    void call(api.saveRule(draftToRule(ruleToDraft(rule, enabled), rule.steamAppId)));
  };

  const statusLabel = automation
    ? automation.running
      ? t("Running")
      : automation.enabled
        ? t("Stopped")
        : t("Idle")
    : t("Loading automation...");

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Workflow size={18} />}
          title={t("Automation")}
          subtitle={t("Background rules, live lighting and Valve GSI in one place.")}
        />

        <Card>
          <SectionTitle
            icon={<Power size={16} />}
            title={t("Background automation")}
            subtitle={t("Runs rules and live lighting while LX-Hub-Next is open.")}
            right={
              <Switch
                checked={enabledDraft}
                disabled={!automation}
                onChange={setEnabledDraft}
                label={t("Background automation")}
              />
            }
          />
          <div className="flex flex-wrap items-center gap-2">
            <Pill
              icon={<Activity size={12} />}
              tone={automation?.running ? "success" : "default"}
            >
              {statusLabel}
            </Pill>
            {automation?.activeRuleName ? (
              <Pill tone="accent">{automation.activeRuleName}</Pill>
            ) : null}
          </div>
          <div className="mt-3 grid grid-cols-2 gap-2 text-[11px]">
            <div className="rounded-xl border border-line bg-panel/50 px-3 py-2">
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                {t("Active rule")}
              </div>
              <div className="mt-1 truncate text-ink">
                {automation?.activeRuleName ?? t("No rule matched")}
              </div>
            </div>
            <div className="rounded-xl border border-line bg-panel/50 px-3 py-2">
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                {t("Active game")}
              </div>
              <div className="mt-1 truncate text-ink">
                {automation?.activeGame ?? "—"}
              </div>
            </div>
          </div>
          {automation?.error ? (
            <p className="mt-3 rounded-xl border border-danger/30 bg-danger/5 px-3 py-2 text-[11px] leading-relaxed text-danger">
              {t("Error: {message}", { message: deviceText(automation.error) })}
            </p>
          ) : null}
          {automation?.warnings.map((warning) => (
            <p
              key={warning}
              className="mt-2 text-[11px] leading-relaxed text-inkFaint"
            >
              {deviceText(warning)}
            </p>
          ))}
        </Card>

        {supportsRgb ? (
          <Card>
            <SectionTitle
              icon={<Sparkles size={16} />}
              title={t("Live lighting")}
              subtitle={t("Host-driven RGB effects from the active device.")}
            />
            <div className="grid grid-cols-2 gap-1.5">
              {modes.map((entry) => {
                const Icon = MODE_ICONS[entry.mode];
                const active = lightingDraft === entry.mode;
                return (
                  <button
                    key={entry.mode}
                    type="button"
                    disabled={!automation}
                    onClick={() => setLightingDraft(entry.mode)}
                    className={cn(
                      "flex items-center gap-2 rounded-xl border px-3 py-2 text-xs font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40",
                      active
                        ? "border-accent/70 bg-accent/15 text-accent"
                        : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                    )}
                  >
                    <Icon size={15} />
                    {entry.label}
                  </button>
                );
              })}
            </div>
            {automation?.effectiveLighting &&
            automation.effectiveLighting !== automation.liveLighting ? (
              <p className="mt-3 rounded-xl border border-accent/30 bg-accent/5 px-3 py-2 text-[11px] text-accent">
                {t("Rule override: {mode}", {
                  mode: modeLabel(automation.effectiveLighting),
                })}
              </p>
            ) : null}
            {automation?.samplerActive ? (
              <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
                {automation.samplerError
                  ? deviceText(automation.samplerError)
                  : automation.samplerAvailable
                    ? t("Sampler active")
                    : t("Waiting for the host sampler...")}
              </p>
            ) : null}
          </Card>
        ) : (
          <Card>
            <SectionTitle
              icon={<Lightbulb size={16} />}
              title={t("Live lighting")}
              subtitle={t("Connect an RGB-capable device to enable host-driven lighting.")}
            />
          </Card>
        )}

        <Card>
          <SectionTitle
            icon={<Radio size={16} />}
            title={t("Valve GSI")}
            subtitle={t("Game State Integration listener for CS2 and Dota 2.")}
            right={
              <Switch
                checked={gsiDraft}
                disabled={!automation}
                onChange={setGsiDraft}
                label={t("Valve GSI")}
              />
            }
          />
          <div className="flex flex-wrap items-center gap-2">
            <Pill
              icon={<Radio size={12} />}
              tone={
                automation?.gsi.listening
                  ? "success"
                  : automation?.gsi.error
                    ? "danger"
                    : "default"
              }
            >
              {automation?.gsi.listening
                ? t("Listening")
                : automation?.gsi.error
                  ? t("Unavailable")
                  : t("Off")}
            </Pill>
            {automation ? (
              <span className="font-mono text-[11px] text-inkFaint">
                {automation.gsi.bind}:{automation.gsi.port}
              </span>
            ) : null}
          </div>
          {automation?.gsi.lastGame ? (
            <p className="mt-3 truncate text-xs text-inkMuted">
              {automation.gsi.lastGame}
            </p>
          ) : (
            <p className="mt-3 text-[11px] text-inkFaint">
              {t("Waiting for a game payload...")}
            </p>
          )}
          {automation?.gsi.enabled && automation && !automation.running ? (
            <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
              {t("Enable Background automation to start the GSI listener.")}
            </p>
          ) : null}
          {automation?.gsi.error ? (
            <p className="mt-2 text-[11px] leading-relaxed text-danger">
              {deviceText(automation.gsi.error)}
            </p>
          ) : null}
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden px-8 py-6">
          <SectionTitle
            icon={<ListTree size={18} />}
            title={t("Game / Window rules")}
            subtitle={t("Match the GSI game name and apply a profile or lighting mode.")}
          />
          <div className="flex min-h-0 flex-1 gap-5">
            <div className="w-[330px] shrink-0 overflow-y-auto pb-2">
              <Card>
                <SectionTitle
                  icon={draft.id ? <Pencil size={16} /> : <Plus size={16} />}
                  title={draft.id ? t("Edit rule") : t("New rule")}
                />
                <div className="flex flex-col gap-3">
                  <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                    {t("Rule name")}
                    <input
                      value={draft.name}
                      spellCheck={false}
                      onChange={(event) =>
                        setDraft({ ...draft, name: event.target.value })
                      }
                      placeholder={t("Game rule")}
                      className={INPUT_CLASS}
                    />
                  </label>

                  <div>
                    <div className="mb-2 text-[10px] uppercase tracking-widest text-inkFaint">
                      {t("Trigger")}
                    </div>
                    <div className="flex flex-col gap-2">
                      <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                        {t("Process")}
                        <input
                          value={draft.process}
                          spellCheck={false}
                          disabled
                          title={t("Process and Steam app id triggers require focused-window detection, which is not wired yet.")}
                          className={INPUT_CLASS}
                        />
                      </label>
                      <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                        {t("Window title")}
                        <input
                          value={draft.windowTitle}
                          spellCheck={false}
                          onChange={(event) =>
                            setDraft({
                              ...draft,
                              windowTitle: event.target.value,
                            })
                          }
                          placeholder="Counter-Strike 2"
                          className={INPUT_CLASS}
                        />
                        <span className="text-[10px] leading-relaxed text-inkFaint">
                          {t("Matched against the GSI game name.")}
                        </span>
                      </label>
                      <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                        {t("Steam app id")}
                        <input
                          value={draft.steamAppId}
                          inputMode="numeric"
                          spellCheck={false}
                          disabled
                          title={t("Process and Steam app id triggers require focused-window detection, which is not wired yet.")}
                          className={INPUT_CLASS}
                        />
                      </label>
                      <p className="text-[10px] leading-relaxed text-inkFaint">
                        {t("Process and Steam app id triggers require focused-window detection, which is not wired yet.")}
                      </p>
                    </div>
                  </div>

                  <div>
                    <div className="mb-2 text-[10px] uppercase tracking-widest text-inkFaint">
                      {t("Target")}
                    </div>
                    <div className="grid grid-cols-2 gap-1.5">
                      {(["profile", "lighting"] as const).map((target) => (
                        <button
                          key={target}
                          type="button"
                          onClick={() => setDraft({ ...draft, target })}
                          className={cn(
                            "rounded-xl border px-3 py-2 text-xs font-semibold transition-colors",
                            draft.target === target
                              ? "border-accent/70 bg-accent/15 text-accent"
                              : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                          )}
                        >
                          {target === "profile"
                            ? t("Profile slot")
                            : t("Lighting")}
                        </button>
                      ))}
                    </div>
                  </div>

                  {draft.target === "profile" ? (
                    <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                      {t("Profile slot")}
                      <select
                        value={draft.profileSlot}
                        onChange={(event) =>
                          setDraft({
                            ...draft,
                            profileSlot: Number(event.target.value),
                          })
                        }
                        className={INPUT_CLASS}
                      >
                        {Array.from({ length: profileSlotCount }, (_, index) => (
                          <option key={index} value={index}>
                            {t("Slot {number}", { number: index + 1 })}
                          </option>
                        ))}
                      </select>
                    </label>
                  ) : (
                    <label className="flex flex-col gap-1 text-[11px] text-inkMuted">
                      {t("Lighting mode")}
                      <select
                        value={draft.lightingMode}
                        onChange={(event) =>
                          setDraft({
                            ...draft,
                            lightingMode: event.target.value as LiveLightingMode,
                          })
                        }
                        className={INPUT_CLASS}
                      >
                        {modes.map((entry) => (
                          <option key={entry.mode} value={entry.mode}>
                            {entry.label}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}

                  <div className="flex items-center justify-between gap-3 rounded-xl border border-line bg-panel/40 px-3 py-2">
                    <div className="text-xs font-medium text-ink">
                      {t("Rule enabled")}
                    </div>
                    <Switch
                      checked={draft.enabled}
                      onChange={(enabled) =>
                        setDraft({ ...draft, enabled })
                      }
                      label={t("Rule enabled")}
                    />
                  </div>

                  {draft.steamAppId.trim() !== "" && !steamValid ? (
                    <p className="text-[11px] text-danger">
                      {t("Steam app id must be a positive number.")}
                    </p>
                  ) : null}
                  {automation && draft.windowTitle.trim() === "" &&
                  draft.steamAppId.trim() === "" &&
                  draft.process.trim() === "" ? (
                    <p className="text-[11px] text-inkFaint">
                      {t("At least one trigger is required.")}
                    </p>
                  ) : null}

                  <div className="grid grid-cols-2 gap-2">
                    <Button
                      variant="primary"
                      icon={draft.id ? <Pencil size={15} /> : <Plus size={15} />}
                      disabled={!dirty || !canSave}
                      onClick={() => void saveActive()}
                    >
                      {draft.id ? t("Update rule") : t("Add rule")}
                    </Button>
                    {draft.id ? (
                      <Button
                        variant="subtle"
                        onClick={() => resetRuleForm()}
                      >
                        {t("Cancel")}
                      </Button>
                    ) : null}
                  </div>
                </div>
              </Card>
            </div>

            <div className="min-w-0 flex-1 overflow-y-auto pb-2">
              {!automation || automation.rules.length === 0 ? (
                <div className="flex h-full flex-col">
                  <EmptyState
                    icon={<ListTree size={22} />}
                    title={t("No rules yet")}
                    hint={t("Add a rule to switch profiles or lighting when a game or window matches.")}
                  />
                </div>
              ) : (
                <div className="flex flex-col gap-3">
                  {automation.rules.map((rule) => {
                    const active = automation.activeRuleId === rule.id;
                    const targetLabel =
                      rule.target === "lighting"
                        ? t("Lighting: {mode}", {
                            mode: modeLabel(rule.lightingMode ?? "off"),
                          })
                        : t("Slot {number}", {
                            number: (rule.profileSlot ?? 0) + 1,
                          });
                    return (
                      <div
                        key={rule.id}
                        className={cn(
                          "rounded-2xl border p-4 transition-colors",
                          active
                            ? "border-accent/60 bg-accent/[0.06]"
                            : "border-line bg-card/80",
                        )}
                      >
                        <div className="flex items-start justify-between gap-3">
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="truncate text-sm font-semibold text-ink">
                                {rule.name}
                              </span>
                              {active ? (
                                <Pill tone="accent">{t("Active")}</Pill>
                              ) : null}
                              {!rule.enabled ? (
                                <Pill>{t("Disabled")}</Pill>
                              ) : null}
                            </div>
                            <div className="mt-2 flex flex-wrap gap-1.5">
                              {rule.process ? (
                                <span className="rounded-md border border-line bg-panel/60 px-2 py-0.5 font-mono text-[10px] text-inkMuted">
                                  {rule.process}
                                </span>
                              ) : null}
                              {rule.windowTitle ? (
                                <span className="rounded-md border border-line bg-panel/60 px-2 py-0.5 font-mono text-[10px] text-inkMuted">
                                  “{rule.windowTitle}”
                                </span>
                              ) : null}
                              {rule.steamAppId != null ? (
                                <span className="rounded-md border border-line bg-panel/60 px-2 py-0.5 font-mono text-[10px] text-inkMuted">
                                  Steam {rule.steamAppId}
                                </span>
                              ) : null}
                            </div>
                          </div>
                          <Switch
                            checked={rule.enabled}
                            onChange={(enabled) => toggleRule(rule, enabled)}
                            label={rule.name}
                          />
                        </div>
                        <div className="mt-3 flex items-center justify-between gap-2 border-t border-line pt-3">
                          <div className="flex min-w-0 items-center gap-2 text-[11px] text-inkMuted">
                            <Sparkles size={13} />
                            <span className="truncate">{targetLabel}</span>
                          </div>
                          <div className="flex items-center gap-1.5">
                            <Button
                              variant="ghost"
                              className="px-2.5 py-1.5"
                              aria-label={t("Edit rule")}
                              title={t("Edit rule")}
                              icon={<Pencil size={14} />}
                              onClick={() => resetRuleForm(ruleToDraft(rule))}
                            />
                            <Button
                              variant="danger"
                              className="px-2.5 py-1.5"
                              aria-label={t("Delete rule")}
                              title={t("Delete rule")}
                              icon={<Trash2 size={14} />}
                              onClick={() => void call(api.deleteRule(rule.id))}
                            />
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      </Stage>
    </Page>
  );
}
