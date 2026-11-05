type Backup = { id: string; time: number };

type Props = {
  busy: boolean;
  backups: Backup[];
  onBackup: () => void;
  onApply: (id: string) => void;
  onDelete: (id: string) => void;
};

export function BackupPage(props: Props) {
  return (
    <section className="card">
      <h2>备份桌面布局</h2>
      <div className="row">
        <button className="primary" disabled={props.busy} onClick={props.onBackup}>
          立即备份
        </button>
        <span className="hint" style={{ alignSelf: "center" }}>
          每天自动备份一次,保留最近 7 份(盒子/壁纸/Dock 配置)。
        </span>
      </div>
      <div
        style={{ marginTop: 10, display: "flex", flexDirection: "column", gap: 6 }}
      >
        {props.backups.length === 0 && (
          <span style={{ fontSize: 12, opacity: 0.5 }}>还没有备份</span>
        )}
        {props.backups.map((b) => (
          <div key={b.id} style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span className="path" style={{ flex: 1, whiteSpace: "normal" }}>
              {new Date(b.time * 1000).toLocaleString("zh-CN", { hour12: false })}
            </span>
            <button onClick={() => props.onApply(b.id)}>应用</button>
            <button onClick={() => props.onDelete(b.id)}>删除</button>
          </div>
        ))}
      </div>
    </section>
  );
}
