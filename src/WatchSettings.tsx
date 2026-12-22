import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Conv, SettingsPatch } from "./types";
import { ChatMark } from "./MessageCard";
import { invalidKeywords, watchEntries } from "./settingsModel";

export function WatchSettings({
  entries,
  patch,
}: {
  entries: string[];
  patch: (changes: SettingsPatch, immediate?: boolean) => void;
}) {
  // 文本草稿保留换行与光标位置，不被自动保存回声或托盘广播重置。
  const [text, setText] = useState(() => entries.join("\n"));
  const [editing, setEditing] = useState(!entries.length);
  const [convs, setConvs] = useState<Conv[] | null>(null);
  const [scanErr, setScanErr] = useState("");
  const [scanning, setScanning] = useState(false);
  const [hits, setHits] = useState<Map<string, number>>(new Map());
  const [filter, setFilter] = useState("");
  const short = invalidKeywords(text);
  const aliases = new Set(
    entries.flatMap((line) =>
      line
        .toLowerCase()
        .split("|")
        .map((a) => a.trim()),
    ),
  );
  const visible = convs?.filter((c) => c.chat_name.toLowerCase().includes(filter.trim().toLowerCase()));

  useEffect(() => {
    let live = true;
    const refresh = () => {
      if (document.hidden) return;
      void invoke<[string, number][]>("get_watch_hits").then((list) => {
        if (live) setHits(new Map(list));
      });
    };
    refresh();
    const timer = window.setInterval(refresh, 30_000);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      live = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);

  const update = (value: string, immediate = false) => {
    setText(value);
    patch({ watchlist: watchEntries(value) }, immediate);
  };

  const scan = async () => {
    setScanErr("");
    setScanning(true);
    try {
      const result = await invoke<Conv[]>("scan_conversations");
      if (!result.length) {
        setScanErr("未读到会话，请打开 QQ 的会话列表后重试。");
        return;
      }
      setConvs(result);
      setEditing(false);
      setFilter("");
    } catch (err) {
      setConvs(null);
      setScanErr(String(err));
    } finally {
      setScanning(false);
    }
  };

  return (
    <section>
      <div className="section-head">
        <h1>关注列表</h1>
        <div className="actions">
          <button
            className="plain"
            disabled={scanning}
            onClick={() => {
              setEditing(!editing);
              setScanErr("");
              setConvs(null);
            }}
          >
            {editing ? "完成" : "编辑"}
          </button>
          <button
            className={convs ? "" : "primary"}
            disabled={scanning}
            onClick={() => {
              if (convs) setConvs(null);
              else void scan();
            }}
          >
            {!scanning && !convs && (
              <svg className="line-icon" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
                <path d="M3 8h10M8 3v10" />
              </svg>
            )}
            {scanning ? "扫描中…" : convs ? "关闭扫描结果" : "从 QQ 添加"}
          </button>
        </div>
      </div>
      <span className="sr-only" role="status">
        {scanning ? "正在读取 QQ 会话" : visible ? `找到 ${visible.length} 个会话` : ""}
      </span>
      {scanErr && (
        <div className="error" role="alert">
          {scanErr}
        </div>
      )}
      {editing && (
        <>
          <textarea
            id="watch-list"
            aria-label="关注词"
            rows={6}
            aria-describedby={"watch-help" + (short ? " watch-warning" : "")}
            value={text}
            onChange={(e) => update(e.target.value)}
            placeholder={"开黑小队|黑店\n下午场比赛群"}
          />
          <p className="hint" id="watch-help">
            每行一个群名或好友名。别名用 | 分隔，忽略英文大小写。
          </p>
        </>
      )}
      {short && (
        <p id="watch-warning" className="error" role="alert">
          每个词和别名至少需要 2 个字符，过短的词会被忽略。
        </p>
      )}
      {!editing &&
        !convs &&
        (entries.length > 0 ? (
          <>
            <div className="list-key">
              <span>会话或关键词</span>
              <span>近 24 小时提醒</span>
            </div>
            {entries.map((k) => {
              const [name = k, ...otherNames] = k
                .split("|")
                .map((s) => s.trim())
                .filter(Boolean);
              return (
                <div className="setting-row watch-row" key={k}>
                  <ChatMark name={name} />
                  <span className="watch-name">
                    {name}
                    {otherNames.length > 0 && <small>{otherNames.join("、")}</small>}
                  </span>
                  <span className="hit-count">{hits.get(k) ?? 0} 次</span>
                </div>
              );
            })}
          </>
        ) : (
          <p className="hint">点击「编辑」输入关键词，或从 QQ 会话列表添加。</p>
        ))}
      {convs && (
        <>
          <input
            className="conv-filter"
            type="search"
            placeholder={`搜索 ${convs.length} 个会话`}
            aria-label="按会话名称筛选"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
          {!visible?.length ? (
            <p className="hint">没有匹配的会话</p>
          ) : (
            <div className="conv-list">
              {visible.map((c, i) => {
                const name = c.chat_name.trim();
                const added = aliases.has(name.toLowerCase());
                const tooShort = Array.from(name).length < 2;
                return (
                  <button
                    className="conv-item"
                    key={`${name}-${i}`}
                    disabled={added || tooShort}
                    onClick={() => update([...watchEntries(text), name].join("\n"), true)}
                  >
                    <ChatMark name={name} />
                    <span className="conv-name">{name}</span>
                    <span className="conv-raw">
                      {c.sender ? c.sender + "：" : ""}
                      {c.preview}
                    </span>
                    <span className="conv-action">{added ? "已关注" : tooShort ? "名称过短" : "+ 关注"}</span>
                  </button>
                );
              })}
            </div>
          )}
        </>
      )}
    </section>
  );
}
