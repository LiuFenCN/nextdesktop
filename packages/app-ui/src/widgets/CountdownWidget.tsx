// Countdown widget — days until a date, plus hours/minutes/seconds. The target
// is a widget option so several countdowns can coexist (New Year, a trip).
import { useEffect, useState } from "react";
import type { BodyProps } from "./Panel";
import { pad } from "./model";

/** Local ISO string for `datetime-local` (`YYYY-MM-DDTHH:MM`). */
function toLocalInput(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function nextNewYear(): Date {
  const now = new Date();
  return new Date(now.getFullYear() + 1, 0, 1, 0, 0, 0);
}

export function CountdownWidget({ widget, onOptions }: BodyProps) {
  const targetStr = typeof widget.options.target === "string" ? widget.options.target : "";
  const label = typeof widget.options.label === "string" ? widget.options.label : "元旦";
  const target = targetStr ? new Date(targetStr) : null;
  const [now, setNow] = useState(() => Date.now());
  const [editing, setEditing] = useState(false);
  const [draftTarget, setDraftTarget] = useState(targetStr || toLocalInput(nextNewYear()));
  const [draftLabel, setDraftLabel] = useState(label);

  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    if (!editing) {
      setDraftTarget(targetStr || toLocalInput(nextNewYear()));
      setDraftLabel(label);
    }
  }, [targetStr, label, editing]);

  if (!targetStr) {
    return (
      <div className="nw-count nw-empty">
        <span className="nw-empty-glyph">⏳</span>
        <div>
          <div className="nw-empty-title">还没有设置倒计时</div>
          <button className="nw-chip" data-no-drag onClick={() => setEditing(true)}>
            设置目标日期
          </button>
        </div>
        {editing ? (
          <CountdownForm
            draftTarget={draftTarget}
            draftLabel={draftLabel}
            onTarget={setDraftTarget}
            onLabel={setDraftLabel}
            onCancel={() => setEditing(false)}
            onSave={() => {
              if (!draftTarget) return;
              onOptions({ target: draftTarget, label: draftLabel.trim() || "倒计时" });
              setEditing(false);
            }}
          />
        ) : null}
      </div>
    );
  }

  const diff = (target ? target.getTime() : now) - now;
  const future = diff > 0;
  const totalSec = Math.max(0, Math.floor(Math.abs(diff) / 1000));
  const days = Math.floor(totalSec / 86400);
  const hours = Math.floor((totalSec % 86400) / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;

  if (editing) {
    return (
      <div className="nw-count">
        <CountdownForm
          draftTarget={draftTarget}
          draftLabel={draftLabel}
          onTarget={setDraftTarget}
          onLabel={setDraftLabel}
          onCancel={() => setEditing(false)}
          onSave={() => {
            if (!draftTarget) return;
            onOptions({ target: draftTarget, label: draftLabel.trim() || "倒计时" });
            setEditing(false);
          }}
        />
      </div>
    );
  }

  return (
    <div className="nw-count">
      <div className="nw-count-head">
        <span>{label}</span>
        <button className="nw-chip" data-no-drag onClick={() => setEditing(true)}>
          设置
        </button>
      </div>
      <div className="nw-count-num">
        {days}
        <span className="nw-count-unit">天</span>
      </div>
      <div className="nw-count-sub">
        {future ? "还有" : "已过去"} {pad(hours)}:{pad(mins)}:{pad(secs)}
      </div>
      <div className="nw-count-foot">
        {target ? `${target.getFullYear()}-${pad(target.getMonth() + 1)}-${pad(target.getDate())}` : ""}
      </div>
    </div>
  );
}

function CountdownForm({
  draftTarget,
  draftLabel,
  onTarget,
  onLabel,
  onSave,
  onCancel,
}: {
  draftTarget: string;
  draftLabel: string;
  onTarget: (v: string) => void;
  onLabel: (v: string) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="nw-count-form" data-no-drag>
      <input
        data-no-drag
        className="nw-input"
        value={draftLabel}
        placeholder="名称（元旦）"
        onChange={(e) => onLabel(e.target.value)}
      />
      <input
        data-no-drag
        className="nw-input"
        type="datetime-local"
        value={draftTarget}
        onChange={(e) => onTarget(e.target.value)}
      />
      <div className="nw-count-actions">
        <button className="nw-chip" data-no-drag onClick={onCancel}>
          取消
        </button>
        <button className="nw-chip on" data-no-drag onClick={onSave}>
          保存
        </button>
      </div>
    </div>
  );
}
