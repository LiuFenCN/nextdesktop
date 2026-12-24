export function AboutPage() {
  return (
    <section className="card">
      <h2>关于</h2>
      <div style={{ textAlign: "center", padding: "18px 0" }}>
        <div style={{ fontSize: 20, fontWeight: 650 }}>NextDesktop</div>
        <div className="muted" style={{ marginTop: 6 }}>
          壁纸引擎 · 桌面整理 · Dock
        </div>
        <div className="muted" style={{ marginTop: 14 }}>
          当前版本:0.1.0
        </div>
      </div>
    </section>
  );
}
