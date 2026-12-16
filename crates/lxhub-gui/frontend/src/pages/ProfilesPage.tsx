import { Download, Layers, RefreshCw, Upload } from "lucide-react";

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
} from "../components/ui";
import { useApp } from "../store";

export function ProfilesPage() {
  const { state, dispatch, call } = useApp();
  const { device, profiles, activeProfile, backupPath } = state;

  if (!device || !device.connected) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Layers size={22} />}
            title="No mouse connected"
            hint="Connect a mouse to read, activate and back up its onboard profiles."
          />
        </Stage>
      </Page>
    );
  }

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Layers size={18} />}
          title="Profiles"
          subtitle="Onboard memory profiles stored on the device itself."
        />

        <Card>
          <div className="flex items-center justify-between">
            <div>
              <div className="text-[10px] uppercase tracking-widest text-inkFaint">
                Active slot
              </div>
              <div className="mt-1 font-mono text-lg font-semibold text-ink">
                {device.activeProfileName}
              </div>
            </div>
            <Pill tone="accent">Slot {device.activeProfileSlot + 1}</Pill>
          </div>
          <p className="mt-2 text-[11px] text-inkFaint">
            {profiles.length > 0
              ? `${profiles.length} profile(s) loaded.`
              : "Profiles are read on demand — press Refresh."}
          </p>
          <Button
            variant="ghost"
            className="mt-3 w-full"
            icon={<RefreshCw size={15} />}
            onClick={() => void call(api.refreshProfiles())}
          >
            Refresh profiles
          </Button>
        </Card>

        <Card>
          <SectionTitle
            icon={<Download size={16} />}
            title="Backup & restore"
            subtitle="A JSON snapshot of every onboard profile."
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
              Backup
            </Button>
            <Button
              variant="ghost"
              icon={<Upload size={15} />}
              disabled={backupPath.trim().length === 0}
              onClick={() => void call(api.restoreProfiles(backupPath.trim()))}
            >
              Restore
            </Button>
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-hidden px-8 py-6">
          <SectionTitle
            icon={<Layers size={18} />}
            title="Onboard profiles"
            subtitle="Activate a slot to switch the device to its stored DPI stages, rate and bindings."
          />
          {profiles.length === 0 ? (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Layers size={22} />}
                title="No profiles loaded yet"
                hint="Press Refresh profiles to read the onboard memory from the device."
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
                        {profile.name}
                      </div>
                      <div className="mt-0.5 font-mono text-[11px] text-inkFaint">
                        Slot {profile.index + 1}
                      </div>
                    </div>
                    {profile.active ? <Pill tone="accent">Active</Pill> : null}
                  </div>
                  <p className="mt-2 text-[11px] leading-relaxed text-inkMuted">
                    {profile.summary}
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
                  <div className="mt-4 flex items-center justify-between">
                    <span className="font-mono text-[11px] text-inkFaint">
                      {profile.rate}
                    </span>
                    <Button
                      variant={profile.active ? "subtle" : "primary"}
                      disabled={profile.active}
                      onClick={() => void call(api.activateProfile(profile.index))}
                    >
                      {profile.active ? "In use" : "Activate"}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
