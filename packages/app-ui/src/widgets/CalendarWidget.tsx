// Calendar widget — month grid, Monday-first (Chinese desktop convention),
// today marked in the accent color. Pure view; no data source needed.
import { useState } from "react";
import type { BodyProps } from "./Panel";

const WD = ["一", "二", "三", "四", "五", "六", "日"];

export function CalendarWidget(_props: BodyProps) {
  const today = new Date();
  const [cursor, setCursor] = useState({ y: today.getFullYear(), m: today.getMonth() });
  const first = new Date(cursor.y, cursor.m, 1);
  // Monday-first column index for the 1st.
  const lead = (first.getDay() + 6) % 7;
  const days = new Date(cursor.y, cursor.m + 1, 0).getDate();
  const cells = Array.from({ length: lead + days }, (_, i) => (i < lead ? 0 : i - lead + 1));
  while (cells.length % 7 !== 0) cells.push(0);

  const isThisMonth =
    today.getFullYear() === cursor.y && today.getMonth() === cursor.m;

  const shift = (delta: number) => {
    setCursor((c) => {
      const d = new Date(c.y, c.m + delta, 1);
      return { y: d.getFullYear(), m: d.getMonth() };
    });
  };

  return (
    <div className="nw-cal">
      <div className="nw-cal-head">
        <button className="nw-nav" data-no-drag onClick={() => shift(-1)} title="上个月">
          ‹
        </button>
        <button
          className="nw-cal-title"
          data-no-drag
          onClick={() => setCursor({ y: today.getFullYear(), m: today.getMonth() })}
          title="回到本月"
        >
          {cursor.y} 年 {cursor.m + 1} 月
        </button>
        <button className="nw-nav" data-no-drag onClick={() => shift(1)} title="下个月">
          ›
        </button>
      </div>
      <div className="nw-cal-grid nw-cal-wd">
        {WD.map((d) => (
          <span key={d}>{d}</span>
        ))}
      </div>
      <div className="nw-cal-grid">
        {cells.map((d, i) => {
          const on = d > 0 && isThisMonth && d === today.getDate();
          const weekend = i % 7 >= 5;
          return (
            <span
              key={i}
              className={`nw-cal-cell${on ? " on" : ""}${weekend ? " we" : ""}`}
            >
              {d || ""}
            </span>
          );
        })}
      </div>
      {isThisMonth ? null : (
        <div className="nw-cal-foot">今天 {today.getMonth() + 1} 月 {today.getDate()} 日</div>
      )}
    </div>
  );
}
