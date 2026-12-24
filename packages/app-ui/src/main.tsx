import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import "./glass.css";
import { bootTheme } from "./theme-boot";
import "./styles.css";

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);

bootTheme();
