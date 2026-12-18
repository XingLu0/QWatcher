import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function Diagnostics() {
  const [exporting, setExporting] = useState(false);
  const [path, setPath] = useState("");
  const [exportError, setExportError] = useState("");
  const [dump, setDump] = useState("");
  const [reading, setReading] = useState(false);
  const [feedback, setFeedback] = useState("");

  const exportSummary = async () => {
    setPath("");
    setExportError("");
    setExporting(true);
    try {
      setPath(await invoke<string>("export_diagnostics"));
    } catch (err) {
      setExportError(String(err));
    } finally {
      setExporting(false);
    }
  };

  const readTree = async () => {
    setFeedback("");
    setReading(true);
    try {
      const s = await invoke<string>("dump_qq_tree", { maxDepth: 20, maxChildren: 60 });
      setDump(s);
    } catch (err) {
      setFeedback("读取失败，" + String(err));
    } finally {
      setReading(false);
    }
  };

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(dump);
      setFeedback("已复制，请先检查内容再分享。");
    } catch {
      setFeedback("复制失败，请在文本框中手动选择并复制。");
    }
  };

  return (
    <>
      <section>
        <h2>诊断摘要</h2>
        <p className="hint">仅含版本、配置统计和通道等诊断信息，不含关注词、消息正文或原始日志。</p>
        <div className="row">
          <button className="primary" disabled={exporting} onClick={exportSummary}>
            {exporting ? "正在导出…" : "导出摘要"}
          </button>
        </div>
        {path && (
          <p className="hint" role="status">
            已生成 {path}
          </p>
        )}
        {exportError && (
          <div className="error" role="alert">
            导出失败，{exportError}
          </div>
        )}
      </section>
      <section>
        <h2>QQ 窗口 UI 树</h2>
        <p className="hint" id="tree-privacy">
          仅用于排查 QQ 界面识别问题。原始内容可能包含群名、昵称和聊天正文，离开此页会清除预览。
        </p>
        <div className="row">
          {dump ? (
            <>
              <button onClick={copy}>复制原始内容</button>
              <button
                onClick={() => {
                  setDump("");
                  setFeedback("");
                }}
              >
                清除预览
              </button>
            </>
          ) : (
            <button onClick={readTree} disabled={reading} aria-describedby="tree-privacy">
              {reading ? "读取中…" : "查看 UI 树"}
            </button>
          )}
        </div>
        {feedback && (
          <p className="hint" role="status">
            {feedback}
          </p>
        )}
        {dump && <textarea aria-label="QQ 窗口 UI 树" className="dump" value={dump} readOnly rows={12} />}
      </section>
    </>
  );
}
