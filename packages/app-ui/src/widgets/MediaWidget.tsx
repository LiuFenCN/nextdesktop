// Media widget — now-playing label (window-title probe, same source as the
// dock) plus master volume and transport keys. No SMTC, no fake spectrum:
// what is shown is exactly what the engine can observe.
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { BodyProps } from "./Panel";

type Session = { id: string; name: string; active: boolean; system: boolean };
type AudioSnap = { master: number; muted: boolean; sessions: Session[] };
type NowPlaying = { label: string; app: string } | null;

export function MediaWidget(_props: BodyProps) {
  const [audio, setAudio] = useState<AudioSnap | null>(null);
  const [track, setTrack] = useState<NowPlaying>(null);
  const [vol, setVol] = useState(50);
  const volTimer = useRef<number | null>(null);
  const draggingVol = useRef(false);

  useEffect(() => {
    let stopped = false;
    const pullAudio = async () => {
      try {
        const a = await invoke<AudioSnap>("audio_panel");
        if (stopped) return;
        setAudio(a);
        if (!draggingVol.current) setVol(a.master);
      } catch {
        /* mixer unavailable */
      }
    };
    const pullTrack = async () => {
      try {
        const n = await invoke<NowPlaying>("media_now_playing");
        if (!stopped) setTrack(n);
      } catch {
        /* no player */
      }
    };
    void pullAudio();
    void pullTrack();
    const idA = window.setInterval(() => void pullAudio(), 3000);
    const idT = window.setInterval(() => void pullTrack(), 3000);
    return () => {
      stopped = true;
      window.clearInterval(idA);
      window.clearInterval(idT);
      if (volTimer.current) window.clearTimeout(volTimer.current);
    };
  }, []);

  const pushVol = (value: number) => {
    setVol(value);
    if (volTimer.current) window.clearTimeout(volTimer.current);
    volTimer.current = window.setTimeout(() => {
      volTimer.current = null;
      void invoke("audio_set_master", { pct: Math.round(value) }).catch(() => undefined);
    }, 120);
  };

  const toggleMute = () => {
    const next = !(audio?.muted ?? false);
    setAudio((a) => (a ? { ...a, muted: next } : a));
    void invoke("audio_set_master_mute", { muted: next }).catch(() => undefined);
  };

  const cmd = (c: "prev" | "toggle" | "next") => {
    void invoke("media_command", { cmd: c }).catch(() => undefined);
  };

  const active = audio?.sessions?.find((s) => s.active && !s.system)?.name;

  return (
    <div className="nw-media">
      <div className="nw-media-now">
        <span className="nw-media-glyph">{audio?.muted ? "🔇" : "♪"}</span>
        <div className="nw-media-text">
          <div className="nw-media-title">{track?.label || "未检测到播放器"}</div>
          <div className="nw-media-sub">
            {track?.app || active || "打开播放器后自动识别"}
          </div>
        </div>
      </div>
      <div className="nw-media-row">
        <button className="nw-tbtn" data-no-drag onClick={() => cmd("prev")} title="上一首">
          ⏮
        </button>
        <button className="nw-tbtn" data-no-drag onClick={() => cmd("toggle")} title="播放/暂停">
          ⏯
        </button>
        <button className="nw-tbtn" data-no-drag onClick={() => cmd("next")} title="下一首">
          ⏭
        </button>
        <div className="nw-vol">
          <button className="nw-tbtn" data-no-drag onClick={toggleMute} title={audio?.muted ? "取消静音" : "静音"}>
            {audio?.muted ? "🔇" : "🔊"}
          </button>
          <input
            type="range"
            min={0}
            max={100}
            value={Math.round(vol)}
            data-no-drag
            onChange={(e) => pushVol(Number(e.target.value))}
            onPointerDown={() => {
              draggingVol.current = true;
            }}
            onPointerUp={() => {
              draggingVol.current = false;
            }}
            title="主音量"
          />
          <span className="nw-vol-num">{Math.round(vol)}</span>
        </div>
      </div>
    </div>
  );
}
