// Quick note — QuickNote / Big Sur notes idea. Text lives in the widget's
// `options.text` in nextdesktop-widgets.json, so a restart keeps it.
import { useEffect, useRef, useState } from "react";
import type { BodyProps } from "./Panel";

export function NoteWidget({ widget, onOptions }: BodyProps) {
  const stored = typeof widget.options.text === "string" ? widget.options.text : "";
  const storedTitle = typeof widget.options.title === "string" ? widget.options.title : "桌面便签";
  const [text, setText] = useState(stored);
  const [title, setTitle] = useState(storedTitle);
  const [editingTitle, setEditingTitle] = useState(false);
  const timer = useRef<number | null>(null);

  // External edits (the settings page) must reach the note; only overwrite
  // while the local debounce is idle, or a keystroke in flight would be
  // clobbered by the save echo.
  useEffect(() => {
    if (timer.current === null) setText(stored);
  }, [stored]);
  useEffect(() => {
    if (!editingTitle) setTitle(storedTitle);
  }, [storedTitle, editingTitle]);

  const schedule = (value: string) => {
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      onOptions({ text: value });
    }, 600);
  };

  return (
    <div className="nw-note">
      {editingTitle ? (
        <input
          className="nw-note-title-input"
          data-no-drag
          autoFocus
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onBlur={() => {
            setEditingTitle(false);
            onOptions({ title: title.trim() || "桌面便签" });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
      ) : (
        <button className="nw-note-title" data-no-drag onClick={() => setEditingTitle(true)} title="点击改名">
          {title}
        </button>
      )}
      <textarea
        className="nw-note-body"
        data-no-drag
        value={text}
        placeholder="随手记点什么…"
        spellCheck={false}
        onChange={(e) => {
          setText(e.target.value);
          schedule(e.target.value);
        }}
      />
      <div className="nw-note-foot">自动保存到 widgets 配置</div>
    </div>
  );
}
