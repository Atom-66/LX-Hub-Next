import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Save, TriangleAlert, Undo2 } from "lucide-react";

import { Button, cn } from "./components/ui";
import { useLanguage } from "./i18n";
import { useApp } from "./store";

/** A page's manual-save contract registered with the shared save bar. */
export interface ManualSaveConfig {
  dirty: boolean;
  saving?: boolean;
  canSave?: boolean;
  save: () => Promise<boolean>;
  discard: () => void;
}

interface ActiveBinding extends ManualSaveConfig {
  key: string;
}

export interface ManualSaveController {
  active: ActiveBinding | null;
  dirty: boolean;
  savedFlash: boolean;
  saving: boolean;
  pending: boolean;
  /** Briefly shows the "Saved" confirmation without running a save. */
  flashSaved: () => void;
  requestGuarded: (action: () => void) => void;
  resolvePending: (choice: "save" | "discard" | "cancel") => Promise<void>;
  saveActive: () => Promise<boolean>;
  discardActive: () => void;
}

interface InternalContext extends ManualSaveController {
  setActive: (binding: ActiveBinding) => void;
  clearActive: (key: string) => void;
}

const ManualSaveContext = createContext<InternalContext | null>(null);

/** Provides one shared dirty/save/discard channel for the active screen. */
export function ManualSaveProvider({ children }: { children: ReactNode }) {
  const { dispatch } = useApp();
  const { t } = useLanguage();
  const tRef = useRef(t);
  tRef.current = t;
  const [active, setActiveState] = useState<ActiveBinding | null>(null);
  const activeRef = useRef<ActiveBinding | null>(null);
  const [pending, setPending] = useState(false);
  const pendingRef = useRef<(() => void) | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);
  const flashTimer = useRef<number | null>(null);

  const setActive = useCallback((binding: ActiveBinding) => {
    const previous = activeRef.current;
    activeRef.current = binding;
    if (
      !previous ||
      previous.key !== binding.key ||
      previous.dirty !== binding.dirty ||
      previous.saving !== binding.saving ||
      previous.canSave !== binding.canSave
    ) {
      setActiveState(binding);
    }
  }, []);

  const clearActive = useCallback((key: string) => {
    if (activeRef.current?.key === key) {
      activeRef.current = null;
      setActiveState(null);
    }
  }, []);

  const flashSaved = useCallback(() => {
    setSavedFlash(true);
    if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setSavedFlash(false), 1800);
  }, []);

  useEffect(
    () => () => {
      if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    },
    [],
  );

  const saveActive = useCallback(async () => {
    const current = activeRef.current;
    if (!current || !current.dirty || current.canSave === false || saving) return false;
    setSaving(true);
    try {
      const ok = await current.save();
      if (ok) {
        const translate = tRef.current;
        dispatch({
          type: "event",
          payload: { type: "toast", message: translate("Saved"), error: false },
        });
        flashSaved();
      }
      return ok;
    } catch {
      return false;
    } finally {
      setSaving(false);
    }
  }, [dispatch, flashSaved, saving]);

  const discardActive = useCallback(() => {
    const current = activeRef.current;
    if (!current) return;
    current.discard();
    const translate = tRef.current;
    dispatch({
      type: "event",
      payload: {
        type: "toast",
        message: translate("Changes discarded"),
        error: false,
      },
    });
  }, [dispatch]);

  const requestGuarded = useCallback((action: () => void) => {
    const current = activeRef.current;
    if (current?.dirty) {
      pendingRef.current = action;
      setPending(true);
      return;
    }
    action();
  }, []);

  const resolvePending = useCallback(
    async (choice: "save" | "discard" | "cancel") => {
      const action = pendingRef.current;
      if (choice === "cancel") {
        pendingRef.current = null;
        setPending(false);
        return;
      }
      if (choice === "discard") {
        activeRef.current?.discard();
        pendingRef.current = null;
        setPending(false);
        action?.();
        return;
      }
      const ok = await saveActive();
      if (ok) {
        pendingRef.current = null;
        setPending(false);
        action?.();
      }
    },
    [saveActive],
  );

  const value = useMemo<InternalContext>(
    () => ({
      active,
      dirty: Boolean(active?.dirty),
      savedFlash,
      saving,
      pending,
      flashSaved,
      requestGuarded,
      resolvePending,
      saveActive,
      discardActive,
      setActive,
      clearActive,
    }),
    [
      active,
      savedFlash,
      saving,
      pending,
      flashSaved,
      requestGuarded,
      resolvePending,
      saveActive,
      discardActive,
      setActive,
      clearActive,
    ],
  );

  return <ManualSaveContext.Provider value={value}>{children}</ManualSaveContext.Provider>;
}

function useManualSaveContext(): InternalContext {
  const context = useContext(ManualSaveContext);
  if (!context) throw new Error("Manual save hooks require ManualSaveProvider");
  return context;
}

/** Registers the active screen's dirty state and save/discard handlers. */
export function useManualSave(key: string, config: ManualSaveConfig) {
  const { setActive, clearActive } = useManualSaveContext();
  const saveRef = useRef(config.save);
  const discardRef = useRef(config.discard);
  saveRef.current = config.save;
  discardRef.current = config.discard;

  useEffect(() => {
    setActive({
      key,
      dirty: config.dirty,
      saving: config.saving ?? false,
      canSave: config.canSave ?? true,
      save: () => saveRef.current(),
      discard: () => discardRef.current(),
    });
  }, [key, config.dirty, config.saving, config.canSave, setActive]);

  useEffect(() => () => clearActive(key), [key, clearActive]);
}

export function useManualSaveController(): ManualSaveController {
  const context = useManualSaveContext();
  return useMemo(
    () => ({
      active: context.active,
      dirty: context.dirty,
      savedFlash: context.savedFlash,
      saving: context.saving,
      pending: context.pending,
      flashSaved: context.flashSaved,
      requestGuarded: context.requestGuarded,
      resolvePending: context.resolvePending,
      saveActive: context.saveActive,
      discardActive: context.discardActive,
    }),
    [
      context.active,
      context.dirty,
      context.savedFlash,
      context.saving,
      context.pending,
      context.flashSaved,
      context.requestGuarded,
      context.resolvePending,
      context.saveActive,
      context.discardActive,
    ],
  );
}

/** Consistent manual-save toolbar rendered beneath the top bar on every screen. */
export function ManualSaveBar() {
  const { t } = useLanguage();
  const { active, dirty, savedFlash, saving, saveActive, discardActive } =
    useManualSaveController();
  const canSave = dirty && active?.canSave !== false && !saving;
  const label = savedFlash
    ? t("Saved")
    : dirty
      ? t("Unsaved changes")
      : t("All changes saved");

  return (
    <div
      data-testid="manual-save-bar"
      className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-line bg-panel/40 px-5 py-2"
    >
      <div className="flex min-w-0 items-center gap-2 text-xs">
        <span
          className={cn(
            "h-2 w-2 shrink-0 rounded-full",
            savedFlash
              ? "bg-success"
              : dirty
                ? "animate-pulse bg-warning"
                : "bg-success/60",
          )}
        />
        <span
          data-testid="dirty-indicator"
          data-dirty={dirty ? "true" : "false"}
          className={cn(
            "truncate font-medium",
            savedFlash ? "text-success" : dirty ? "text-warning" : "text-inkFaint",
          )}
        >
          {label}
        </span>
      </div>
      <div className="flex items-center gap-2">
        <Button
          type="button"
          variant="ghost"
          data-testid="manual-discard"
          className="px-3 py-1.5 text-xs"
          icon={<Undo2 size={14} />}
          disabled={!dirty || saving}
          onClick={discardActive}
        >
          {t("Discard changes")}
        </Button>
        <Button
          type="button"
          variant="primary"
          data-testid="manual-save"
          className="px-3 py-1.5 text-xs"
          icon={<Save size={14} />}
          disabled={!canSave}
          onClick={() => void saveActive()}
        >
          {saving ? t("Saving...") : t("Save")}
        </Button>
      </div>
    </div>
  );
}

/** Confirmation shown before leaving a screen or closing with unsaved edits. */
export function UnsavedChangesDialog() {
  const { t } = useLanguage();
  const { active, pending, saving, resolvePending } = useManualSaveController();
  if (!pending) return null;
  const canSave = active?.canSave !== false;
  return (
    <div
      data-testid="unsaved-dialog"
      className="fixed inset-0 z-50 flex items-center justify-center bg-void/70 p-4 backdrop-blur-sm"
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md rounded-2xl border border-warning/40 bg-card p-5 shadow-card"
      >
        <div className="flex items-start gap-3">
          <div className="icon-tile text-warning">
            <TriangleAlert size={18} />
          </div>
          <div className="min-w-0">
            <h2 className="text-sm font-semibold text-ink">{t("Unsaved changes")}</h2>
            <p className="mt-1 text-xs leading-relaxed text-inkMuted">
              {t("You have unsaved changes on this screen. Save them before leaving?")}
            </p>
          </div>
        </div>
        <div className="mt-4 flex flex-wrap justify-end gap-2">
          <Button
            type="button"
            variant="ghost"
            data-testid="unsaved-cancel"
            className="px-3 py-1.5 text-xs"
            disabled={saving}
            onClick={() => void resolvePending("cancel")}
          >
            {t("Cancel")}
          </Button>
          <Button
            type="button"
            variant="danger"
            data-testid="unsaved-discard"
            className="px-3 py-1.5 text-xs"
            disabled={saving}
            onClick={() => void resolvePending("discard")}
          >
            {t("Discard changes")}
          </Button>
          <Button
            type="button"
            variant="primary"
            data-testid="unsaved-save"
            className="px-3 py-1.5 text-xs"
            disabled={saving || !canSave}
            onClick={() => void resolvePending("save")}
          >
            {saving ? t("Saving...") : t("Save")}
          </Button>
        </div>
      </div>
    </div>
  );
}
