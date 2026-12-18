import { useEffect, useReducer, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import type { Msg } from "./types";
import { subscribeConfig } from "./configEvents";
import { MessageCard, messageStyle } from "./MessageCard";
import { FADE_MS, lifetime, nextBoundary, reduceOverlay } from "./overlayState";

export default function Overlay() {
  const [state, dispatch] = useReducer(reduceOverlay, { config: null, messages: [], now: 0 });
  const [error, setError] = useState("");
  const list = useRef<HTMLDivElement>(null);
  const { config, messages, now } = state;
  const deadline = nextBoundary(state);
  const locked = config?.overlay_locked;
  const ttl = lifetime(config);
  const clear = () => dispatch({ type: "clear", now: Date.now() });

  useEffect(() => {
    const unsubscribe = subscribeConfig((config) => dispatch({ type: "config", config, now: Date.now() }), setError);
    const incoming = listen<Msg>("qq:new-message", (e) => {
      dispatch({ type: "message", message: e.payload, now: Date.now() });
    });
    const reset = listen("qq:clear", clear);
    return () => {
      unsubscribe();
      void incoming.then((f) => f());
      void reset.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (locked && list.current) list.current.scrollTop = 0;
  }, [locked]);

  useEffect(() => {
    if (deadline === null) return;
    let timer: number;
    const schedule = () => {
      const now = Date.now();
      if (now < deadline) {
        timer = window.setTimeout(schedule, deadline - now);
      } else {
        dispatch({ type: "tick", now });
      }
    };
    schedule();
    return () => window.clearTimeout(timer);
  }, [deadline]);

  const lock = () => {
    setError("");
    void invoke("set_overlay_interactive", { interactive: false }).catch((e) => setError(String(e)));
  };
  if (!config)
    return error ? (
      <div className="overlay-guide" role="alert">
        {error}
      </div>
    ) : null;

  return (
    <div className={"overlay" + (config.performance_mode ? " perf" : "")} style={messageStyle(config)}>
      {!locked && error && (
        <div className="overlay-guide error" role="alert">
          {error}
        </div>
      )}
      {!locked && (
        <div className="overlay-bar" title="拖动顶栏移动，拖动边缘调整大小" data-tauri-drag-region>
          <span className="bar-title" data-tauri-drag-region>
            <svg aria-hidden="true" width="12" height="16" viewBox="0 0 12 16" fill="currentColor">
              {[3, 8, 13].map((y) => (
                <g key={y}>
                  <circle cx="3" cy={y} r="1.2" />
                  <circle cx="8" cy={y} r="1.2" />
                </g>
              ))}
            </svg>
            {messages.length ? `${messages.length} / ${config.max_messages}` : "拖动定位"}
          </span>
          <div className="bar-actions">
            <button className="bar-btn" onClick={() => emit("qq:clear").catch(clear)}>
              清空
            </button>
            <button className="bar-btn" onClick={lock}>
              锁定并穿透
            </button>
          </div>
        </div>
      )}
      <div ref={list} className={"overlay-list" + (locked ? "" : " scrollable")}>
        {!locked && messages.length === 0 && config.watchlist.length === 0 && (
          <button
            className="overlay-guide"
            onClick={() => {
              setError("");
              void invoke("show_main_window", { page: "watch" }).catch((e) => setError(String(e)));
            }}
          >
            添加关注
          </button>
        )}
        {messages.map((message) => (
          <MessageCard
            key={message.id}
            message={message}
            interactive={!locked}
            expiring={ttl > 0 && message.at + ttl - now <= FADE_MS}
          />
        ))}
      </div>
    </div>
  );
}
