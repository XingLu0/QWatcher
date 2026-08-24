import React from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Settings from "./Settings";
import Overlay from "./Overlay";
import TrayMenu from "./TrayMenu";
import "./styles.css";

// 多窗口共用同一前端，按窗口 label 渲染不同页面
const label = getCurrentWindow().label;

createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {label === "overlay" ? <Overlay /> : label === "tray-menu" ? <TrayMenu /> : <Settings />}
  </React.StrictMode>,
);
