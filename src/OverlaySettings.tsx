import { memo, useState } from "react";
import { MessageCard, messageStyle } from "./MessageCard";
import { NumberField } from "./NumberField";
import type { AppConfig, SettingsPatch } from "./types";

const example = { id: 0, chat: "开黑小队", sender: "小北", text: "人齐了，下一局一起？", at: Date.now() };

type Props = {
  cfg: AppConfig;
  patch: (changes: SettingsPatch) => void;
  reset: () => void;
};

// 滑动参数时只更新卡片，背景的矢量路径不随每一帧重建。
const Landscape = memo(function Landscape({ night }: { night: boolean }) {
  return (
    <svg className="landscape" viewBox="0 0 400 260" preserveAspectRatio="none" aria-hidden="true">
      {night && (
        <path
          fill="#fff"
          d="M56 54h2v2h-2zM146 14h2v2h-2zM211 62h2v2h-2zM97 37h3v3h-3zM173 45h1v1h-1zM362 24h2v2h-2zM262 80h1v1h-1zM225 21h2v2h-2z"
        />
      )}
      <path
        fill="var(--far)"
        d="M0 90 37 78 65 89 134 56 160 74 183 79 222 104 252 95 268 98 306 84 352 96 400 71V260H0Z"
      />
      <path fill="var(--mid)" d="M0 74 68 108 103 115 130 133 212 162 283 131 309 128 400 98V260H0Z" />
      <path fill="var(--near)" d="M0 139 59 151 117 184 200 203 286 161 339 150 400 117V260H0Z" />
      <path fill="var(--ridge)" d="M0 161 31 170 58 190 120 204 168 230 242 214 294 193 349 177 400 149V260H0Z" />
      <g fill="var(--forest)">
        <path d="M0 176Q100 198 186 248Q305 215 400 185V260H0Z" />
        {Array.from({ length: 48 }, (_, i) => {
          const x = i * 8.6;
          const y = x < 185 ? 179 + x * 0.38 : 250 - (x - 185) * 0.296;
          const h = (12 + ((i * 37) % 21)) * (0.42 + Math.abs(x - 193) / 156);
          return (
            <path
              key={i}
              transform={`translate(${x} ${y}) scale(${h / 40})`}
              d="M0-40-5-24-2-25-8-12-4-14-11 3H11L4-14 8-12 2-25 5-24Z"
            />
          );
        })}
      </g>
    </svg>
  );
});

// 使用有明暗交界的本地背景，方便对比透明度和模糊效果。切换场景仅影响示例。
function Preview({ cfg }: { cfg: AppConfig }) {
  const [night, setNight] = useState(() => window.matchMedia("(prefers-color-scheme: dark)").matches);
  return (
    <div className="preview-pane">
      <div className="section-head">
        <h2>效果预览</h2>
        <div className="scene-toggle" role="group" aria-label="预览背景">
          <button aria-pressed={!night} onClick={() => setNight(false)}>
            <svg className="line-icon" viewBox="0 0 20 20" width="16" height="16" aria-hidden="true">
              <circle cx="10" cy="10" r="3.5" />
              <path d="M10 1v2M10 17v2M1 10h2M17 10h2M3.6 3.6 5 5M15 15l1.4 1.4M3.6 16.4 5 15M15 5l1.4-1.4" />
            </svg>
            白天
          </button>
          <button aria-pressed={night} onClick={() => setNight(true)}>
            <svg className="line-icon" viewBox="0 0 20 20" width="16" height="16" aria-hidden="true">
              <path d="M9 2.2A8 8 0 1 0 17.8 12 7.1 7.1 0 0 1 9 2.2Z" />
            </svg>
            夜间
          </button>
        </div>
      </div>
      <div
        className={"appearance-sample" + (cfg.performance_mode ? " perf" : "")}
        data-night={night}
        style={messageStyle(cfg)}
      >
        <Landscape night={night} />
        <MessageCard message={example} />
      </div>
    </div>
  );
}

export function OverlaySettings({ cfg, patch, reset }: Props) {
  return (
    <section className="appearance">
      <div className="section-head">
        <h1>悬浮窗</h1>
        <button className="plain" onClick={reset} title="移回主屏幕">
          <svg className="line-icon" aria-hidden="true" width="16" height="16" viewBox="0 0 20 20">
            <path d="M3 8a7 7 0 1 1 1 7M3 3v5h5" />
          </svg>
          重置位置
        </button>
      </div>
      <div className="appearance-layout">
        <Preview cfg={cfg} />
        <div className="appearance-fields">
          <NumberField
            slider
            label="背景不透明度"
            value={Math.round(cfg.opacity * 100)}
            min={0}
            max={100}
            suffix="%"
            onChange={(v) => patch({ opacity: v / 100 })}
          />
          <NumberField
            slider
            label="文字不透明度"
            value={Math.round(cfg.text_opacity * 100)}
            min={0}
            max={100}
            suffix="%"
            onChange={(v) => patch({ text_opacity: v / 100 })}
          />
          <NumberField
            slider
            label="字号"
            value={cfg.font_size}
            min={10}
            max={32}
            suffix="px"
            onChange={(v) => patch({ font_size: v })}
          />
          <NumberField
            label="最多显示条数"
            value={cfg.max_messages}
            min={1}
            max={50}
            suffix="条"
            onChange={(v) => patch({ max_messages: v })}
          />

          <NumberField
            label="自动隐藏"
            value={cfg.auto_hide_seconds}
            min={0}
            max={300}
            suffix="秒"
            hint="仅锁定时生效，0 秒为常驻"
            onChange={(v) => patch({ auto_hide_seconds: v })}
          />
          <label className="setting-row">
            <span>
              性能模式 <small>关闭背景模糊</small>
            </span>
            <input
              type="checkbox"
              checked={cfg.performance_mode}
              onChange={(e) => patch({ performance_mode: e.target.checked })}
            />
          </label>
        </div>
      </div>
    </section>
  );
}
