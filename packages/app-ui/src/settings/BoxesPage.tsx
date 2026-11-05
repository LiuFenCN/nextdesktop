import { BoxesManager } from "../boxes-manager";

type BoxTheme = { opacity: number; blur: number; showTitle: boolean };
type Rule = { exts: string; boxId: string };
type BoxOption = { id: string; title: string };

type Props = {
  busy: boolean;
  boxTheme: BoxTheme;
  rules: Rule[];
  boxOptions: BoxOption[];
  onThemeField: (patch: Partial<BoxTheme>) => void;
  onSaveRules: (rules: Rule[]) => void;
  onFirstBoxId: () => string;
  onRunOrganize: () => void;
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
      </section>
      <section className="card">
        <h2>整理规则</h2>
        <p className="hint" style={{ marginTop: 0 }}>
          按后缀把桌面文件自动归入对应盒子。逗号分隔多个后缀,例如 .jpg,.png。
        </p>
        {props.rules.map((r, i) => (
          <div
            key={i}
            style={{ display: "flex", gap: 8, alignItems: "center", margin: "6px 0" }}
          >
            <input
              className="input"
              style={{ maxWidth: 220 }}
              value={r.exts}
              placeholder=".jpg,.png"
              onChange={(e) => {
                const next = [...props.rules];
                next[i] = { ...r, exts: e.target.value };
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
              props.onSaveRules([...props.rules, { exts: "", boxId: props.onFirstBoxId() }])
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
      </section>
    </>
  );
}
