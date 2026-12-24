import { BoxesManager } from "../boxes-manager";

type BoxTheme = { opacity: number; blur: number; showTitle: boolean; autoCollapse: boolean };
type Rule = { exts: string; keywords: string; boxId: string };
type BoxOption = { id: string; title: string };

type Props = {
  busy: boolean;
  boxTheme: BoxTheme;
  rules: Rule[];
  boxOptions: BoxOption[];
  autoOrganize: boolean;
  onThemeField: (patch: Partial<BoxTheme>) => void;
  onSaveRules: (rules: Rule[]) => void;
  onFirstBoxId: () => string;
  onRunOrganize: () => void;
  onAutoOrganize: (on: boolean) => void;
  onLog: (line: string) => void;
};

const ROW_STYLE = {
  display: "flex",
  alignItems: "center",
  gap: 10,
  fontSize: 12,
  margin: "6px 0",
};

const LABEL_STYLE = { width: 90, opacity: 0.8 };

export function BoxesPage(props: Props) {
  const { boxTheme } = props;
  return (
    <>
      <section className="card">
        <h2>桌面盒子(对标 DeskBox)</h2>
        <BoxesManager onLog={props.onLog} />
      </section>
      <section className="card">
        <h2>盒子主题</h2>
        <label style={ROW_STYLE}>
          <span style={LABEL_STYLE}>不透明度</span>
          <input
            type="range"
            min={0.2}
            max={0.98}
            step={0.02}
            value={boxTheme.opacity}
            onChange={(e) => props.onThemeField({ opacity: Number(e.target.value) })}
            style={{ flex: 1 }}
          />
          <span style={{ width: 34, textAlign: "right", opacity: 0.8 }}>
            {Math.round(boxTheme.opacity * 100)}%
          </span>
        </label>
        <label style={ROW_STYLE}>
          <span style={LABEL_STYLE}>模糊度</span>
          <input
            type="range"
            min={0}
            max={40}
            step={1}
            value={boxTheme.blur}
            onChange={(e) => props.onThemeField({ blur: Number(e.target.value) })}
            style={{ flex: 1 }}
          />
          <span style={{ width: 34, textAlign: "right", opacity: 0.8 }}>
            {boxTheme.blur}px
          </span>
        </label>
        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12.5,
            margin: "6px 0",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={boxTheme.showTitle}
            onChange={(e) => props.onThemeField({ showTitle: e.target.checked })}
          />
          显示盒子标题栏
        </label>
        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12.5,
            margin: "6px 0",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={boxTheme.autoCollapse}
            onChange={(e) => props.onThemeField({ autoCollapse: e.target.checked })}
          />
          自动折叠(鼠标经过展开,离开折叠;锁定的盒子不受影响)
        </label>
      </section>
      <section className="card">
        <h2>整理规则</h2>
        <p className="hint" style={{ marginTop: 0 }}>
          按后缀或文件名关键词把桌面文件归入对应盒子,任一匹配即生效。逗号分隔多项,例如后缀
          .jpg,.png 或关键词 截图,发票。
        </p>
        {props.rules.map((r, i) => (
          <div
            key={i}
            style={{ display: "flex", gap: 8, alignItems: "center", margin: "6px 0" }}
          >
            <input
              className="input"
              style={{ maxWidth: 150 }}
              value={r.exts}
              placeholder=".jpg,.png"
              onChange={(e) => {
                const next = [...props.rules];
                next[i] = { ...r, exts: e.target.value };
                props.onSaveRules(next);
              }}
            />
            <input
              className="input"
              style={{ maxWidth: 150 }}
              value={r.keywords}
              placeholder="关键词:截图,发票"
              onChange={(e) => {
                const next = [...props.rules];
                next[i] = { ...r, keywords: e.target.value };
                props.onSaveRules(next);
              }}
            />
            <span style={{ fontSize: 12, opacity: 0.6 }}>→</span>
            <select
              value={r.boxId}
              onChange={(e) => {
                const next = [...props.rules];
                next[i] = { ...r, boxId: e.target.value };
                props.onSaveRules(next);
              }}
            >
              <option value="">选择盒子…</option>
              {props.boxOptions.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.title}
                </option>
              ))}
            </select>
            <button
              onClick={() =>
                props.onSaveRules(props.rules.filter((_, j) => j !== i))
              }
            >
              删除
            </button>
          </div>
        ))}
        <div className="row" style={{ marginTop: 10 }}>
          <button
            onClick={() =>
              props.onSaveRules([
                ...props.rules,
                { exts: "", keywords: "", boxId: props.onFirstBoxId() },
              ])
            }
          >
            ＋ 添加规则
          </button>
          <button
            className="primary"
            disabled={props.busy}
            onClick={props.onRunOrganize}
          >
            立即整理桌面
          </button>
        </div>
        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12.5,
            margin: "10px 0 0",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={props.autoOrganize}
            onChange={(e) => props.onAutoOrganize(e.target.checked)}
          />
          实时自动整理(桌面出现匹配文件时自动归入盒子)
        </label>
      </section>
    </>
  );
}
