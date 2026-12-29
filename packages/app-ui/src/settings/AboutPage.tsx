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
        <div className="muted" style={{ marginTop: 18, fontSize: 12, lineHeight: 1.7 }}>
          <div>作者：LiuFenCN（六六）</div>
          <div>
            仓库：<a href="https://github.com/LiuFenCN/nextdesktop" target="_blank" rel="noreferrer">github.com/LiuFenCN/nextdesktop</a>
          </div>
          <div>
            联系：<a href="mailto:792818521@qq.com">792818521@qq.com</a>
          </div>
          <div style={{ marginTop: 8 }}>
            许可：LiuFenCN NonCommercial Attribution License 1.0（非商业免费；商业使用需取得书面授权）
          </div>
        </div>
      </div>
    </section>
  );
}
