import { useLanguage } from "../i18n";
import { useState } from "react";
import { Download, Layers, RefreshCw, Trash2, Upload } from "lucide-react";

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
import { useApp } from "../store";

export function ProfilesPage() {
  const { profileName, deviceText, t } = useLanguage();
  const { state, dispatch, call } = useApp();
  const { device, profiles, activeProfile, backupPath } = state;
  const [confirmSlot, setConfirmSlot] = useState<number | null>(null);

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
          onSelect={(profile) => void call(api.activateProfile(Number(profile.id)))}
          onSaveNew={(name) => void call(api.createProfile(name))}
          onDelete={(profile) => void call(api.deleteProfile(Number(profile.id)))}
          onRestoreDefaults={() => void call(api.restoreDefaultProfiles())}
        />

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
              onClick={() => void call(api.restoreProfiles(backupPath.trim()))}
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
                            void call(api.deleteProfile(profile.index));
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
                          onClick={() => void call(api.activateProfile(profile.index))}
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
