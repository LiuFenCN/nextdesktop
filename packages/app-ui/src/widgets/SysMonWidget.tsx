// System monitor — SysDash / CircuitousTwo idea: two rings for CPU and RAM,
// a disk bar, uptime and battery. The CPU history sparkline is real samples,
// never a canned waveform.
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { BodyProps } from "./Panel";
import { Bar, Ring } from "./Panel";
import { formatUptime } from "./model";

type Stats = {
  cpuPercent: number;
  cpuCount: number;
  memUsedGb: number;
  memTotalGb: number;
  memPercent: number;
  diskUsedGb: number;
  diskTotalGb: number;
  diskPercent: number;
  uptimeSec: number;
  battery: { has: boolean; percent: number; onAc: boolean };
};

const HISTORY = 40;

export function SysMonWidget({ widget }: BodyProps) {
  const [stats, setStats] = useState<Stats | null>(null);
  const [history, setHistory] = useState<number[]>([]);
  const busy = useRef(false);

  useEffect(() => {
    let stopped = false;
    const poll = async () => {
      if (busy.current) return;
      busy.current = true;
      try {
        const s = await invoke<Stats>("system_stats");
        if (stopped) return;
        setStats(s);
        setHistory((prev) => [...prev.slice(-(HISTORY - 1)), s.cpuPercent]);
      } catch {
        /* keep the last frame */
      } finally {
        busy.current = false;
      }
    };
    void poll();
    const id = window.setInterval(() => void poll(), 1500);
    return () => {
      stopped = true;
      window.clearInterval(id);
    };
  }, []);

  if (!stats) {
    return (
      <div className="nw-empty">
        <span className="nw-empty-glyph">▤</span>
        <div>
          <div className="nw-empty-title">正在读取系统指标</div>
          <div className="nw-empty-hint">CPU / 内存 / 磁盘</div>
        </div>
      </div>
    );
  }

  const showDisk = widget.options.disk !== false;
  const showBattery = widget.options.battery !== false && stats.battery.has;
  const path = history
    .map((v, i) => `${(i / Math.max(1, HISTORY - 1)) * 100},${100 - Math.min(100, v)}`)
    .join(" ");

  return (
    <div className="nw-sys">
      <div className="nw-sys-rings">
        <Ring percent={stats.cpuPercent} caption={`CPU · ${stats.cpuCount} 核`} />
        <Ring percent={stats.memPercent} caption={`RAM · ${stats.memUsedGb}G`} />
      </div>
      <div className="nw-spark">
        <span className="nw-spark-label">60s CPU</span>
        <svg viewBox="0 0 100 60" preserveAspectRatio="none" aria-hidden>
          <polyline points={path} fill="none" stroke="var(--accent)" strokeWidth="1.4" vectorEffect="non-scaling-stroke" />
        </svg>
      </div>
      {showDisk ? (
        <Bar
          percent={stats.diskPercent}
          label="磁盘 C:"
          value={`${stats.diskUsedGb} / ${stats.diskTotalGb} GB`}
        />
      ) : null}
      {showBattery ? (
        <Bar
          percent={stats.battery.percent}
          label={stats.battery.onAc ? "电池 · 充电中" : "电池"}
          value={`${stats.battery.percent}%`}
        />
      ) : null}
      <div className="nw-sys-foot">
        <span>内存 {stats.memUsedGb} / {stats.memTotalGb} GB</span>
        <span>已运行 {formatUptime(stats.uptimeSec)}</span>
      </div>
    </div>
  );
}
