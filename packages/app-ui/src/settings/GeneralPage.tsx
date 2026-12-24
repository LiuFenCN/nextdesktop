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
        <h2>壁纸目录</h2>
        <div className="set-actions">
          <button disabled={props.busy} onClick={props.onEditDirs}>
            修改目录…
          </button>
          <button disabled={props.busy} onClick={props.onRescan}>
            重新扫描
          </button>
        </div>
        <p className="hint">
          图片、视频与程序（GLB）目录分开设置；重新扫描会刷新壁纸序列并丢弃已删除的文件。
        </p>
      </section>

      <section className="card">
        <h2>启动与性能</h2>
        <label className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">开机自动启动 NextDesktop</span>
            <span className="set-row__desc">登录 Windows 后在后台恢复壁纸、Dock 与桌面盒子。</span>
          </span>
          <input
            type="checkbox"
            checked={props.autoStart}
            onChange={(e) => props.onToggleAutoStart(e.target.checked)}
          />
        </label>
        <label className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">硬件加速</span>
            <span className="set-row__desc">关闭可解决部分渲染异常，重启 NextDesktop 后生效。</span>
          </span>
          <input
            type="checkbox"
            checked={props.hwAccel}
            onChange={(e) => props.onToggleHwAccel(e.target.checked)}
          />
        </label>
        <label className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">全屏 / 游戏时自动暂停装饰</span>
            <span className="set-row__desc">检测到独占全屏窗口时暂停天气层与壁纸轮换。</span>
          </span>
          <input
            type="checkbox"
            checked={props.pauseFs}
            onChange={(e) => props.onTogglePauseFullscreen(e.target.checked)}
          />
        </label>
        <label className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">使用电池时暂停</span>
            <span className="set-row__desc">拔掉电源后暂停装饰性效果以省电。</span>
          </span>
          <input
            type="checkbox"
            checked={props.pauseBattery}
            onChange={(e) => props.onTogglePauseBattery(e.target.checked)}
          />
        </label>
        {props.suspendInfo && (
          <p className="hint">
            已暂停天气层与壁纸轮换（
            {props.suspendInfo === "fullscreen" ? "全屏应用占用" : "电池供电"}
            ），条件解除后自动恢复。
          </p>
        )}
      </section>

      <section className="card">
        <h2>桌面交互</h2>
        <div className="set-row" style={{ borderTop: 0, paddingTop: 2 }}>
          <span className="set-row__text">
            <span className="set-row__title">双击桌面空白处</span>
            <span className="set-row__desc">显示或隐藏桌面图标与盒子。</span>
          </span>
        </div>
        <div className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">桌面空白处右键</span>
            <span className="set-row__desc">快捷菜单：创建盒子 / 切换图标 / 刷新壁纸。</span>
          </span>
        </div>
      </section>

      <section className="card">
        <h2>运行日志</h2>
        <div className="status">{props.log}</div>
      </section>
    </>
  );
}