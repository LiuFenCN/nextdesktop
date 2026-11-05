import { CHECK_ROW } from "./types";

type Props = {
  busy: boolean;
  log: string;
  autoStart: boolean;
  hwAccel: boolean;
  pauseFs: boolean;
  pauseBattery: boolean;
  suspendInfo: string;
  onEditDirs: () => void;
  onRescan: () => void;
  onToggleAutoStart: (on: boolean) => void;
  onToggleHwAccel: (on: boolean) => void;
  onTogglePauseFullscreen: (on: boolean) => void;
  onTogglePauseBattery: (on: boolean) => void;
};

export function GeneralPage(props: Props) {
  return (
    <>
      <section className="card">
        <h2>常规</h2>
        <div className="row">
          <button disabled={props.busy} onClick={props.onEditDirs}>
            修改目录
          </button>
          <button disabled={props.busy} onClick={props.onRescan}>
            重新扫描
          </button>
          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontSize: 12.5,
              cursor: "pointer",
              alignSelf: "center",
            }}
          >
            <input
              type="checkbox"
              checked={props.autoStart}
              onChange={(e) => props.onToggleAutoStart(e.target.checked)}
            />
            开机自动启动 NexDesk
          </label>
          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontSize: 12.5,
              cursor: "pointer",
              alignSelf: "center",
            }}
          >
            <input
              type="checkbox"
              checked={props.hwAccel}
              onChange={(e) => props.onToggleHwAccel(e.target.checked)}
            />
            硬件加速(关闭可解决渲染异常,重启生效)
          </label>
          <label style={CHECK_ROW}>
            <input
              type="checkbox"
              checked={props.pauseFs}
              onChange={(e) => props.onTogglePauseFullscreen(e.target.checked)}
            />
            全屏/游戏时自动暂停装饰
          </label>
          <label style={CHECK_ROW}>
            <input
              type="checkbox"
              checked={props.pauseBattery}
              onChange={(e) => props.onTogglePauseBattery(e.target.checked)}
            />
            使用电池时暂停(省电)
          </label>
        </div>
        {props.suspendInfo && (
          <p className="muted" style={{ fontSize: 11 }}>
            ⏸ 已暂停天气层与壁纸轮换（
            {props.suspendInfo === "fullscreen" ? "全屏应用占用" : "电池供电"}
            ），条件解除后自动恢复。
          </p>
        )}
        <p className="hint">
          双击桌面空白处显示/隐藏桌面图标 · 桌面空白处右键有快捷菜单(创建盒子 /
          切换图标 / 刷新壁纸)。
        </p>
      </section>
      <section className="card">
        <h2>日志</h2>
        <div className="status">{props.log}</div>
      </section>
    </>
  );
}
