// Clock widget — the anchor every Rainmeter suite builds around (Mond /
// Densa / Sonder). Digital by default, optional dial face, 12/24h, seconds.
import { useEffect, useState } from "react";
import type { BodyProps } from "./Panel";
import { pad, styleOf, WEEKDAYS } from "./model";

function nowParts(d = new Date()) {
  return {
    h24: d.getHours(),
    h12: d.getHours() % 12 || 12,
    m: d.getMinutes(),
    s: d.getSeconds(),
    weekday: WEEKDAYS[(d.getDay() + 6) % 7],
    year: d.getFullYear(),
    month: d.getMonth() + 1,
    day: d.getDate(),
  };
}

export function ClockWidget({ widget, onOptions }: BodyProps) {
  const [t, setT] = useState(nowParts);

  const format = (widget.options.format as string) || "24h";
  const showSeconds = widget.options.seconds === true;
  const showDate = widget.options.date !== false;
  const face = (widget.options.face as string) || "digital";
  const tickMs = face === "dial" || showSeconds ? 1000 : 60_000;
  useEffect(() => {
    let id: number;
    const tick = () => {
      const now = new Date();
      setT(nowParts(now));
      // Re-align after a late callback instead of drifting from wall time.
      id = window.setTimeout(tick, tickMs - (now.getTime() % tickMs));
    };
    tick();
    return () => window.clearTimeout(id);
  }, [tickMs]);

  const faceLabel = face === "dial" ? "切换数字表盘" : "切换指针表盘";
  const faceButton = (
    <button
      type="button"
      className="nw-ghost-corner"
      data-no-drag
      title={faceLabel}
      aria-label={faceLabel}
      onClick={() => onOptions({ face: face === "dial" ? "digital" : "dial" })}
    >
      ◷
    </button>
  );
  const sid = styleOf(widget).id;
  // Type scale is part of the design language: the Swiss and the paper press
  // are built on a numeral that owns most of the panel, the instrument faces
  // stay closer to a readout, and the glass card sits in between.
  const wide = sid === "swiss" || sid === "press";
  const mono = sid === "hud" || sid === "moss";
  // A monospace face is ~0.6em per digit, so the width budget — not the height
  // — is what decides the size once seconds are on screen.
  const big = wide
    ? Math.max(26, Math.min(widget.h * 0.66, widget.w * 0.34))
    : mono
      ? Math.max(15, Math.min(widget.h * 0.46, (widget.w - (showSeconds ? 56 : 40)) / 4.8))
      : Math.max(18, Math.min(widget.h * 0.46, widget.w * 0.26));
  const time = `${format === "12h" ? pad(t.h12) : pad(t.h24)}:${pad(t.m)}`;

  if (face === "dial") {
    const hAng = (t.h24 % 12) * 30 + t.m * 0.5;
    const mAng = t.m * 6 + t.s * 0.1;
    const sAng = t.s * 6;
    return (
      <div className="nw-clock nw-clock-dial">
        {faceButton}
        <svg viewBox="0 0 100 100" className="nw-dial" aria-hidden>
          {Array.from({ length: 12 }, (_, i) => (
            <line
              key={i}
              x1="50"
              y1="6"
              x2="50"
              y2={i % 3 === 0 ? 13 : 10}
              transform={`rotate(${i * 30} 50 50)`}
              stroke="currentColor"
              strokeOpacity={i % 3 === 0 ? 0.55 : 0.22}
              strokeWidth={i % 3 === 0 ? 1.6 : 1}
            />
          ))}
          <line x1="50" y1="50" x2="50" y2="24" transform={`rotate(${hAng} 50 50)`} stroke="currentColor" strokeWidth="4.2" strokeLinecap="round" />
          <line x1="50" y1="50" x2="50" y2="16" transform={`rotate(${mAng} 50 50)`} stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" />
          <line x1="50" y1="50" x2="50" y2="12" transform={`rotate(${sAng} 50 50)`} stroke="var(--accent)" strokeWidth="1.6" strokeLinecap="round" className="nw-dial-sec" />
          <circle cx="50" cy="50" r="2.6" fill="var(--accent)" />
        </svg>
        <div className="nw-dial-side">
          <div className="nw-time-sm">
            {time}
            {showSeconds ? <span className="nw-sec">:{pad(t.s)}</span> : null}
          </div>
          {showDate ? (
            <div className="nw-date">
              {t.weekday} · {t.month}月{t.day}日
            </div>
          ) : null}
        </div>
      </div>
    );
  }

  return (
    <div className="nw-clock">
      {faceButton}
      <div className="nw-time" style={sid === "swiss" ? undefined : { fontSize: big }}>
        {/* Split because the design languages colour the parts differently:
            Swiss drops the minutes a tone, the instrument faces give the
            colon its own rhythm. */}
        <span className="nw-hh">{time.slice(0, 2)}</span>
        <span className="nw-colon">:</span>
        <span className="nw-mm">{time.slice(3)}</span>
        {showSeconds ? <span className="nw-sec">:{pad(t.s)}</span> : null}
      </div>
      {sid === "swiss" || sid === "press" ? <div className="nw-rule" aria-hidden /> : null}
      {showDate ? (
        <div className="nw-date">
          {sid === "press" ? (
            <>
              {t.year} 年 {t.month} 月 {t.day} 日
              <span className="nw-dot" aria-hidden />
            </>
          ) : (
            <>
              {t.weekday}
              <span className="nw-date-sep">·</span>
              {t.month}月{t.day}日
            </>
          )}
        </div>
      ) : null}
      {sid === "hud" ? <div className="nw-tag">SYS // CLK 01</div> : null}
      {sid === "moss" ? <div className="nw-tag">550W · 量子算力</div> : null}
      <div className="nw-clock-meta">
        <button
          className="nw-chip"
          data-no-drag
          onClick={() => onOptions({ format: format === "12h" ? "24h" : "12h" })}
        >
          {format === "12h" ? "12 小时" : "24 小时"}
        </button>
        <button
          className="nw-chip"
          data-no-drag
          onClick={() => onOptions({ seconds: !showSeconds })}
        >
          秒针
        </button>
      </div>
    </div>
  );
}
