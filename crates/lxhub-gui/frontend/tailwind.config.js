/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        void: "#07090e",
        panel: "#0e121b",
        card: "#141925",
        line: "#253044",
        lineStrong: "#36445c",
        accent: "#22d3ee",
        accentSoft: "#67e8f9",
        accentDeep: "#0891b2",
        ink: "#f8fafc",
        inkMuted: "#d2dbe8",
        inkFaint: "#96a6bd",
        success: "#34d399",
        danger: "#f87171",
        warning: "#fbbf24",
      },
      fontFamily: {
        sans: [
          "Inter",
          "ui-sans-serif",
          "system-ui",
          "-apple-system",
          "Segoe UI",
          "Roboto",
          "sans-serif",
        ],
        mono: [
          "JetBrains Mono",
          "ui-monospace",
          "SFMono-Regular",
          "Menlo",
          "Consolas",
          "monospace",
        ],
      },
      boxShadow: {
        glow: "0 1px 2px rgba(0, 0, 0, 0.35)",
        card: "0 10px 28px -22px rgba(0, 0, 0, 0.85)",
      },
      keyframes: {
        "glow-pulse": {
          "0%, 100%": { opacity: "0.55" },
          "50%": { opacity: "0.95" },
        },
        "fade-in": {
          "0%": { opacity: "0", transform: "translateY(6px)" },
          "100%": { opacity: "1", transform: "translateY(0)" },
        },
      },
      animation: {
        "glow-pulse": "glow-pulse 2.4s ease-in-out infinite",
        "fade-in": "fade-in 0.22s ease-out both",
      },
    },
  },
  plugins: [],
};
