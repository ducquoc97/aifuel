import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { Toaster } from "sonner";
import { SessionProvider } from "@/lib/session";
import App from "./App";
import "./index.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <BrowserRouter>
      <SessionProvider>
        <App />
        <Toaster
          position="bottom-right"
          toastOptions={{
            style: {
              background: "var(--canvas)",
              color: "var(--ink)",
              border: "0.5px solid var(--line)",
              borderLeft: "3px solid var(--ok)",
              borderRadius: "var(--r-surface)",
              boxShadow: "var(--shadow-card)",
              fontFamily: "var(--font-sans)",
              fontSize: "12.5px",
            },
          }}
        />
      </SessionProvider>
    </BrowserRouter>
  </StrictMode>,
);
