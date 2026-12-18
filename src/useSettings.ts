import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { subscribeConfig } from "./configEvents";
import { PendingSettings } from "./settingsModel";
import type { AppConfig, SettingsPatch } from "./types";

type SaveState = "idle" | "pending" | "saving" | "saved" | "failed";

export function useSettings() {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [loadError, setLoadError] = useState("");
  const [saveState, setSaveState] = useState<SaveState>("idle");
  const [saveError, setSaveError] = useState("");
  const [actionError, setActionError] = useState("");
  const [shortcutErr, setShortcutErr] = useState<string | null>(null);
  const [queue] = useState(() => new PendingSettings());
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    const unsubscribe = subscribeConfig((snapshot) => setCfg(queue.merge(snapshot)), setLoadError);
    const errors = listen<string>("config:error", (e) => setActionError(e.payload));
    void invoke<string | null>("get_shortcut_error").then(setShortcutErr);
    return () => {
      window.clearTimeout(timer.current);
      unsubscribe();
      void errors.then((f) => f());
    };
  }, [queue]);

  async function flush() {
    const batch = queue.begin();
    if (!batch) return;
    window.clearTimeout(timer.current);
    setSaveState("saving");
    try {
      await invoke("save_config", { patch: batch });
    } catch (err) {
      queue.finish(false);
      setSaveState("failed");
      setSaveError(String(err));
      return;
    }
    queue.finish(true);
    if (Object.keys(batch).some((key) => key.startsWith("shortcut_"))) {
      void invoke<string | null>("get_shortcut_error").then(setShortcutErr);
    }
    window.clearTimeout(timer.current);
    if (queue.pending) {
      setSaveState("pending");
      timer.current = window.setTimeout(flush, 600);
    } else {
      setSaveState("saved");
      timer.current = window.setTimeout(() => setSaveState("idle"), 1500);
    }
  }

  const patch = (changes: SettingsPatch, immediate = false) => {
    queue.edit(changes);
    setCfg((current) => current && { ...current, ...changes });
    setSaveState("pending");
    window.clearTimeout(timer.current);
    if (immediate) void flush();
    else timer.current = window.setTimeout(flush, 600);
  };

  // 托盘、快捷键也能切换的字段实时提交，不能进入延迟保存的队列。
  const action = async (command: string, args?: Record<string, unknown>) => {
    setActionError("");
    try {
      await invoke(command, args);
    } catch (err) {
      setActionError(String(err));
    }
  };

  return {
    cfg,
    loadError,
    patch,
    saveState,
    saveError,
    retry: flush,
    shortcutErr,
    action,
    actionError,
    setActionError,
  };
}
