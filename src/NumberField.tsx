import { useState } from "react";

type Props = {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  suffix?: string;
  slider?: boolean;
  hint?: string;
  onChange: (v: number) => void;
};

// 数字框允许暂时为空或处于输入中间态（例如从 500 输入 1000）。
// 只有完整合法的值才触发保存；失焦时补齐范围，避免每次按键都强制跳回下限。
export function NumberField({ label, value, min, max, step = 1, suffix, slider, hint, onChange }: Props) {
  const [draft, setDraft] = useState<string | null>(null);
  const finish = () => {
    if (draft !== null && draft.trim() !== "" && Number.isFinite(Number(draft))) {
      const n = Math.min(max, Math.max(min, Math.round(Number(draft))));
      if (n !== value) onChange(n);
    }
    setDraft(null);
  };

  return (
    <div className={slider ? "field" : "field two"}>
      <span className="field-label">
        {label}
        {hint && <small>{hint}</small>}
      </span>
      {slider && (
        <input
          className="ctl-range"
          type="range"
          min={min}
          max={max}
          step={step}
          value={value}
          style={{ backgroundSize: `${((value - min) / (max - min)) * 100}% 4px` }}
          aria-label={label}
          aria-valuetext={suffix ? `${value} ${suffix}` : undefined}
          onChange={(e) => onChange(Number(e.target.value))}
        />
      )}
      <span className="ctl-num-wrap">
        <input
          className="ctl-num"
          type="number"
          min={min}
          max={max}
          step={slider ? 1 : step}
          value={draft ?? value}
          aria-label={slider ? `${label}（数值输入）` : label}
          onChange={(e) => {
            setDraft(e.target.value);
            const n = e.target.valueAsNumber;
            if (Number.isInteger(n) && n >= min && n <= max && value !== n) onChange(n);
          }}
          onBlur={finish}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
        {suffix && <span className="ctl-unit">{suffix}</span>}
      </span>
    </div>
  );
}
