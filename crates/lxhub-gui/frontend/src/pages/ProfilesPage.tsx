import { useLanguage } from "../i18n";
import { useState } from "react";
import { Copy, Download, Layers, RefreshCw, Trash2, Upload, Wrench } from "lucide-react";

import { api } from "../api";
import { ProfileToolbar } from "../components/ProfileToolbar";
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
} from "../components/ui";
import { useManualSave, useManualSaveController } from "../manualSave";
import { useApp } from "../store";

type ProfileOp =
  | { kind: "create"; name: string }
  | { kind: "delete"; slot: number }
  | { kind: "copy"; source: number; target: number }
  | { kind: "import"; slot: number; path: string }
  | { kind: "init"; slot: number }
  | { kind: "restoreDefaults" }
  | { kind: "restoreBackup"; path: string };

export function ProfilesPage() {
  const { profileName, deviceText, t } = useLanguage();
  const { state, dispatch, call, callOk } = useApp();
  const { requestGuarded } = useManualSaveController();
  const { device, profiles, activeProfile, backupPath } = state;
  const [pendingOps, setPendingOps] = useState<ProfileOp[]>([]);
  const [confirmSlot, setConfirmSlot] = useState<number | null>(null);
  const [copySource, setCopySource] = useState<number | null>(null);
  const [copyTarget, setCopyTarget] = useState<number | null>(null);
  const [exportSlot, setExportSlot] = useState<number | null>(null);
  const [exportPath, setExportPath] = useState("lxhub-profile.json");
  const [importSlot, setImportSlot] = useState<number | null>(null);
  const [importPath, setImportPath] = useState("lxhub-profile.json");
  const [confirmCopy, setConfirmCopy] = useState(false);
  const [confirmImport, setConfirmImport] = useState(false);

  const dirty = pendingOps.length > 0;
  const queueOp = (op: ProfileOp) => setPendingOps((current) => [...current, op]);
  const discard = () => setPendingOps([]);
  const save = async (): Promise<boolean> => {
    let remaining = [...pendingOps];
    for (const op of pendingOps) {
      const ok =
        op.kind === "create"
          ? await callOk(api.createProfile(op.name))
          : op.kind === "delete"
            ? await callOk(api.deleteProfile(op.slot))
            : op.kind === "copy"
              ? await callOk(api.copyProfile(op.source, op.target))
              : op.kind === "import"
                ? await callOk(api.importProfile(op.slot, op.path))
                : op.kind === "init"
                  ? await callOk(api.initProfile(op.slot))
                  : op.kind === "restoreDefaults"
                    ? await callOk(api.restoreDefaultProfiles())
                    : await callOk(api.restoreProfiles(op.path));
      if (!ok) {
        setPendingOps(remaining);
        return false;
      }
      remaining = remaining.filter((entry) => entry !== op);
    }
    setPendingOps([]);
    return true;
  };
  useManualSave("profiles", { dirty, save, discard, canSave: dirty });

  if (!device || !device.connected) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Layers size={22} />}
            title={t("No mouse connected")}
            hint={t("Connect a mouse to read, activate and back up its onboard profiles.")}
          />
        </Stage>
      </Page>
    );
  }

  if (!device.hasOnboardProfiles) {
    return null;
  }

  const canDelete = profiles.length > 1;
  const canCreate = profiles.length < device.maxProfiles;
  const hasProfile = (slot: number | null) =>
    slot !== null && profiles.some((profile) => profile.index === slot);
  const sourceSlot = hasProfile(copySource) ? (copySource as number) : (profiles[0]?.index ?? 0);
  const targetCandidate =
    hasProfile(copyTarget) && copyTarget !== sourceSlot
      ? (copyTarget as number)
      : (profiles.find((profile) => profile.index !== sourceSlot)?.index ?? sourceSlot);
  const resolvedExportSlot = hasProfile(exportSlot)
    ? (exportSlot as number)
    : (profiles[0]?.index ?? 0);
  const resolvedImportSlot = hasProfile(importSlot)
    ? (importSlot as number)
    : (profiles[0]?.index ?? 0);
  const emptySlots = Array.from({ length: device.maxProfiles }, (_, slot) => slot).filter(
    (slot) => !profiles.some((profile) => profile.index === slot),
  );
  const slotOptions = profiles.map((profile) => (
    <option key={profile.index} value={profile.index}>
      {t("Slot {number}", { number: profile.index + 1 })} · {profileName(profile.name)}
    </option>
  ));
  const selectClass =
    "w-full rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60";

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Layers size={18} />}
          title={t("Profiles")}
          subtitle={t("Onboard memory profiles stored on the device itself.")}
        />

        <Card>
          <div className="flex items-center justify-between">
            <div>
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                {t("Active slot")}
              </div>
              <div className="mt-1 font-mono text-lg font-semibold text-ink">
                {profileName(device.activeProfileName)}
              </div>
            </div>
            <Pill tone="accent">{t("Slot {number}", { number: device.activeProfileSlot + 1 })}</Pill>
          </div>
          <p className="mt-2 text-[11px] text-inkFaint">
            {profiles.length > 0
              ? t("Profiles loaded: {count}", { count: profiles.length })
              : t("Profiles are read on demand — press Refresh.")}
          </p>
          <Button
            variant="ghost"
            className="mt-3 w-full"
            icon={<RefreshCw size={15} />}
            onClick={() => void call(api.refreshProfiles())}
          >
            {t("Refresh profiles")}
          </Button>
        </Card>

        <ProfileToolbar
          icon={<Layers size={16} />}
          title={t("Profile management")}
          subtitle={t("Create a profile in a free slot or restore factory defaults.")}
          profiles={profiles.map((profile) => ({
            id: String(profile.index),
            name: profileName(profile.name),
            isBuiltin: false,
            isActive: profile.index === activeProfile,
          }))}
          saveNewLabel={t("New profile")}
          saveNewDisabled={!canCreate}
          deleteDisabled={!canDelete}
          restoreConfirmText={t("Restore default profiles? Every onboard profile is replaced.")}
          footer={
            canCreate
              ? t("Slots in use: {count} of {max}", {
                  count: profiles.length,
                  max: device.maxProfiles,
                })
              : t("All {max} onboard profile slots are already in use.", {
                  max: device.maxProfiles,
                })
          }
          onSelect={(profile) =>
            requestGuarded(() =>
              void call(api.activateProfile(Number(profile.id))),
            )
          }
          onSaveNew={(name) => queueOp({ kind: "create", name })}
          onDelete={(profile) =>
            queueOp({ kind: "delete", slot: Number(profile.id) })
          }
          onRestoreDefaults={() => queueOp({ kind: "restoreDefaults" })}
        />

        {pendingOps.length > 0 ? (
          <Card className="border-warning/40">
            <SectionTitle
              icon={<Wrench size={16} />}
              title={t("Unsaved profile changes")}
              subtitle={t("These profile operations run when you press Save.")}
            />
            <ul className="space-y-1 text-[11px] text-inkMuted">
              {pendingOps.map((op, index) => (
                <li key={`${op.kind}-${index}`} className="rounded-lg border border-line bg-panel/50 px-2.5 py-1.5">
                  {op.kind === "create"
                    ? t("Create profile {name}", { name: op.name })
                    : op.kind === "delete"
                      ? t("Delete slot {number}", { number: op.slot + 1 })
                      : op.kind === "copy"
                        ? t("Copy slot {source} to {target}", {
                            source: op.source + 1,
                            target: op.target + 1,
                          })
                        : op.kind === "import"
                          ? t("Import into slot {number}", {
                              number: op.slot + 1,
                            })
                          : op.kind === "init"
                            ? t("Initialize slot {number}", {
                                number: op.slot + 1,
                              })
                            : op.kind === "restoreDefaults"
                              ? t("Restore default profiles")
                              : t("Restore profiles from backup file")}
                </li>
              ))}
            </ul>
          </Card>
        ) : null}

        <Card>
          <SectionTitle
            icon={<Copy size={16} />}
            title={t("Profile portability")}
            subtitle={t("Copy, export or import a single onboard profile.")}
          />

          <div className="flex flex-col gap-4">
            <div>
              <div className="text-xs font-medium text-ink">{t("Copy profile")}</div>
              <p className="mt-0.5 text-[11px] text-inkFaint">
                {t("Duplicate an enabled profile into another enabled slot.")}
              </p>
              <div className="mt-2 grid grid-cols-2 gap-2">
                <select
                  aria-label={t("Copy source")}
                  className={selectClass}
                  value={sourceSlot}
                  onChange={(event) => {
                    setCopySource(Number(event.target.value));
                    setConfirmCopy(false);
                  }}
                >
                  {slotOptions}
                </select>
                <select
                  aria-label={t("Copy target")}
                  className={selectClass}
                  value={targetCandidate}
                  disabled={profiles.length < 2}
                  onChange={(event) => {
                    setCopyTarget(Number(event.target.value));
                    setConfirmCopy(false);
                  }}
                >
                  {profiles
                    .filter((profile) => profile.index !== sourceSlot)
                    .map((profile) => (
                      <option key={profile.index} value={profile.index}>
                        {t("Slot {number}", { number: profile.index + 1 })} ·{" "}
                        {profileName(profile.name)}
                      </option>
                    ))}
                </select>
              </div>
              {confirmCopy ? (
                <div className="mt-2 rounded-xl border border-danger/40 bg-danger/5 p-3">
                  <p className="text-xs text-inkMuted">
                    {t("Overwrite slot {target} with a copy of slot {source}?", {
                      source: sourceSlot + 1,
                      target: targetCandidate + 1,
                    })}
                  </p>
                  <div className="mt-2 grid grid-cols-2 gap-2">
                    <Button variant="subtle" onClick={() => setConfirmCopy(false)}>
                      {t("Cancel")}
                    </Button>
                    <Button
                      variant="danger"
                      onClick={() => {
                        setConfirmCopy(false);
                        queueOp({
                          kind: "copy",
                          source: sourceSlot,
                          target: targetCandidate,
                        });
                      }}
                    >
                      {t("Copy profile")}
                    </Button>
                  </div>
                </div>
              ) : (
                <Button
                  variant="ghost"
                  className="mt-2 w-full"
                  icon={<Copy size={15} />}
                  disabled={profiles.length < 2}
                  onClick={() => setConfirmCopy(true)}
                >
                  {t("Copy profile")}
                </Button>
              )}
            </div>

            <div className="border-t border-line pt-4">
              <div className="text-xs font-medium text-ink">{t("Export profile")}</div>
              <select
                aria-label={t("Export slot")}
                className={`${selectClass} mt-2`}
                value={resolvedExportSlot}
                onChange={(event) => setExportSlot(Number(event.target.value))}
              >
                {slotOptions}
              </select>
              <input
                aria-label={t("Export file path")}
                value={exportPath}
                spellCheck={false}
                onChange={(event) => setExportPath(event.target.value)}
                placeholder="lxhub-profile.json"
                className="mt-2 w-full rounded-xl border border-line bg-panel/70 px-3 py-2 font-mono text-xs text-ink outline-none transition-colors focus:border-accent/60"
              />
              <Button
                variant="ghost"
                className="mt-2 w-full"
                icon={<Download size={15} />}
                disabled={profiles.length === 0 || exportPath.trim().length === 0}
                onClick={() =>
                  void call(api.exportProfile(resolvedExportSlot, exportPath.trim()))
                }
              >
                {t("Export profile")}
              </Button>
            </div>

            <div className="border-t border-line pt-4">
              <div className="text-xs font-medium text-ink">{t("Import profile")}</div>
              <p className="mt-0.5 text-[11px] text-inkFaint">
                {t("Accepts LX-Hub-Next JSON or compatible .g502profile summary files.")}
              </p>
              <select
                aria-label={t("Import target slot")}
                className={`${selectClass} mt-2`}
                value={resolvedImportSlot}
                onChange={(event) => {
                  setImportSlot(Number(event.target.value));
                  setConfirmImport(false);
                }}
              >
                {slotOptions}
              </select>
              <input
                aria-label={t("Import file path")}
                value={importPath}
                spellCheck={false}
                onChange={(event) => setImportPath(event.target.value)}
                placeholder="lxhub-profile.json"
                className="mt-2 w-full rounded-xl border border-line bg-panel/70 px-3 py-2 font-mono text-xs text-ink outline-none transition-colors focus:border-accent/60"
              />
              {confirmImport ? (
                <div className="mt-2 rounded-xl border border-danger/40 bg-danger/5 p-3">
                  <p className="text-xs text-inkMuted">
                    {t("Overwrite slot {target} with the imported profile?", {
                      target: resolvedImportSlot + 1,
                    })}
                  </p>
                  <div className="mt-2 grid grid-cols-2 gap-2">
                    <Button variant="subtle" onClick={() => setConfirmImport(false)}>
                      {t("Cancel")}
                    </Button>
                    <Button
                      variant="danger"
                      onClick={() => {
                        setConfirmImport(false);
                        queueOp({
                          kind: "import",
                          slot: resolvedImportSlot,
                          path: importPath.trim(),
                        });
                      }}
                    >
                      {t("Import profile")}
                    </Button>
                  </div>
                </div>
              ) : (
                <Button
                  variant="ghost"
                  className="mt-2 w-full"
                  icon={<Upload size={15} />}
                  disabled={profiles.length === 0 || importPath.trim().length === 0}
                  onClick={() => setConfirmImport(true)}
                >
                  {t("Import profile")}
                </Button>
              )}
            </div>
          </div>
        </Card>

        {device.supportsProfileAutoInit && profiles.length > 0 ? (
          <Card>
            <SectionTitle
              icon={<Wrench size={16} />}
              title={t("Empty slots")}
              subtitle={t("Initialize missing or uninitialized slots from factory defaults.")}
            />
            {emptySlots.length === 0 ? (
              <p className="text-[11px] text-inkFaint">
                {t("Every onboard slot contains a readable profile.")}
              </p>
            ) : (
              <div className="flex flex-col gap-2">
                {emptySlots.map((slot) => (
                  <div key={slot} className="flex items-center justify-between gap-2">
                    <span className="text-xs text-inkMuted">
                      {t("Slot {number}", { number: slot + 1 })}
                    </span>
                    <Button
                      variant="ghost"
                      className="px-2.5 py-1 text-xs"
                      onClick={() => queueOp({ kind: "init", slot })}
                    >
                      {t("Initialize from defaults")}
                    </Button>
                  </div>
                ))}
              </div>
            )}
          </Card>
        ) : null}

        <Card>
          <SectionTitle
            icon={<Download size={16} />}
            title={t("Backup & restore")}
            subtitle={t("A JSON snapshot of every onboard profile.")}
          />
          <input
            value={backupPath}
            spellCheck={false}
            onChange={(event) =>
              dispatch({ type: "backupPath", payload: event.target.value })
            }
            placeholder="lxhub-backup.json"
            className="w-full rounded-xl border border-line bg-panel/70 px-3 py-2 font-mono text-xs text-ink outline-none transition-colors focus:border-accent/60"
          />
          <div className="mt-3 grid grid-cols-2 gap-2">
            <Button
              variant="ghost"
              icon={<Download size={15} />}
              disabled={backupPath.trim().length === 0}
              onClick={() => void call(api.backupProfiles(backupPath.trim()))}
            >
              {t("Backup")}
            </Button>
            <Button
              variant="ghost"
              icon={<Upload size={15} />}
              disabled={backupPath.trim().length === 0}
              onClick={() =>
                queueOp({ kind: "restoreBackup", path: backupPath.trim() })
              }
            >
              {t("Restore")}
            </Button>
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-hidden px-8 py-6">
          <SectionTitle
            icon={<Layers size={18} />}
            title={t("Onboard profiles")}
            subtitle={t("Activate a slot to switch the device to its stored DPI stages, rate and bindings.")}
          />
          {profiles.length === 0 ? (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Layers size={22} />}
                title={t("No profiles loaded yet")}
                hint={t("Press Refresh profiles to read the onboard memory from the device.")}
              />
            </div>
          ) : (
            <div className="grid grid-cols-1 gap-4 overflow-y-auto pb-2 md:grid-cols-2 xl:grid-cols-3">
              {profiles.map((profile) => (
                <div
                  key={profile.index}
                  className={cn(
                    "flex flex-col rounded-2xl border p-4 transition-colors",
                    profile.index === activeProfile
                      ? "border-accent/60 bg-accent/[0.06]"
                      : "border-line bg-card/80",
                  )}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="truncate text-sm font-semibold text-ink">
                        {profileName(profile.name)}
                      </div>
                      <div className="mt-0.5 font-mono text-[11px] text-inkFaint">
                        {t("Slot {number}", { number: profile.index + 1 })}
                      </div>
                    </div>
                    {profile.active ? <Pill tone="accent">{t("Active")}</Pill> : null}
                  </div>
                  <p className="mt-2 text-[11px] leading-relaxed text-inkMuted">
                    {deviceText(profile.summary)}
                  </p>
                  <div className="mt-3 flex flex-wrap gap-1.5">
                    {profile.dpiLevels.map((dpi, index) => (
                      <span
                        key={`${profile.index}-${index}`}
                        className={cn(
                          "rounded-md border px-1.5 py-0.5 font-mono text-[10px]",
                          index === profile.activeDpi
                            ? "border-accent/60 bg-accent/15 text-accent"
                            : "border-line bg-panel/60 text-inkFaint",
                        )}
                      >
                        {dpi}
                      </span>
                    ))}
                  </div>
                  {confirmSlot === profile.index ? (
                    <div className="mt-4 rounded-xl border border-danger/40 bg-danger/5 p-3">
                      <p className="text-xs text-inkMuted">
                        {t("Delete profile {number}? The device stops cycling through it.", {
                          number: profile.index + 1,
                        })}
                      </p>
                      <div className="mt-2 grid grid-cols-2 gap-2">
                        <Button variant="subtle" onClick={() => setConfirmSlot(null)}>
                          {t("Cancel")}
                        </Button>
                        <Button
                          variant="danger"
                          onClick={() => {
                            setConfirmSlot(null);
                            queueOp({
                              kind: "delete",
                              slot: profile.index,
                            });
                          }}
                        >
                          {t("Delete")}
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <div className="mt-4 flex items-center justify-between gap-2">
                      <span className="font-mono text-[11px] text-inkFaint">
                        {profile.rate}
                      </span>
                      <div className="flex items-center gap-2">
                        <Button
                          variant="ghost"
                          aria-label={t("Delete profile {number}", { number: profile.index + 1 })}
                          title={t("Delete profile {number}", { number: profile.index + 1 })}
                          disabled={!canDelete}
                          icon={<Trash2 size={15} />}
                          onClick={() => setConfirmSlot(profile.index)}
                        />
                        <Button
                          variant={profile.active ? "subtle" : "primary"}
                          disabled={profile.active}
                          onClick={() =>
                            requestGuarded(() =>
                              void call(api.activateProfile(profile.index)),
                            )
                          }
                        >
                          {profile.active ? t("In use") : t("Activate")}
                        </Button>
                      </div>
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
