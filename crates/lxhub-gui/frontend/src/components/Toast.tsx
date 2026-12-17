import { useLanguage } from "../i18n";
import { Check, X } from "lucide-react";
import { useEffect } from "react";

import { useApp } from "../store";
import { cn } from "./ui";

export function Toast() {
  const { t, deviceText } = useLanguage();
  const { state, dispatch } = useApp();
  const { toast } = state;

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => dispatch({ type: "dismissToast" }), 4200);
    return () => window.clearTimeout(timer);
  }, [toast, dispatch]);

  if (!toast) return null;

  const message = deviceText(toast.message);
  return (
    <div className="pointer-events-none fixed bottom-5 right-5 z-50">
      <button
        type="button"
        onClick={() => dispatch({ type: "dismissToast" })}
        className={cn(
          "animate-fade-in pointer-events-auto flex max-w-sm items-center gap-2.5 rounded-xl border px-4 py-2.5 text-sm shadow-card backdrop-blur",
          toast.error
            ? "border-danger/40 bg-[#1a1014]/95 text-danger"
            : "border-accent/40 bg-[#0b1518]/95 text-accent",
        )}
      >
        {toast.error ? <X size={15} /> : <Check size={15} />}
        <span className="text-ink">{toast.error ? t("Error: {message}", { message }) : message}</span>
      </button>
    </div>
  );
}
