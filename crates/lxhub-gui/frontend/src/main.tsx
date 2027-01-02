import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import { LanguageProvider } from "./i18n";
import { ManualSaveProvider } from "./manualSave";
import { AppProvider } from "./store";
import "./index.css";

const container = document.getElementById("root");
if (!container) {
  throw new Error("Root element #root not found");
}

createRoot(container).render(
  <StrictMode>
    <LanguageProvider>
      <AppProvider>
        <ManualSaveProvider>
          <App />
        </ManualSaveProvider>
      </AppProvider>
    </LanguageProvider>
  </StrictMode>,
);
