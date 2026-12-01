import { useEffect, useRef, useState } from "react";
import { Box, Input, Text } from "@zenbu-labs/pixel";
import type { NodeHandle, WebViewState } from "@zenbu-labs/pixel";
import type { CommandId } from "shared";
import { Icon } from "./icons";
import type { IconName } from "./icons";
import { TabStrip } from "./tab-strip";
import type { Theme } from "./theme";
import type { ChromeActions, ChromeLayout, TabRow } from "./types";

export interface PreviewControls {
  destination: string;
  shortcut(command: CommandId): string;
  draft: { id: string; selection: string; sending: boolean; error: string } | null;
  submit(text: string): void;
  cancel(): void;
}

function shortcutText(chord: string) {
  return chord
    .replace(/cmd\+/g, "⌘")
    .replace(/ctrl\+/g, "⌃")
    .replace(/alt\+/g, "⌥")
    .replace(/shift\+/g, "⇧")
    .toUpperCase();
}

export function PreviewBar({
  controls,
  actions,
  layout,
  theme,
  state,
  tabs,
  scroll,
  selecting,
  safeRight,
}: {
  controls: PreviewControls;
  actions: ChromeActions;
  layout: ChromeLayout;
  theme: Theme;
  state: WebViewState;
  tabs: TabRow[];
  scroll: boolean;
  selecting: boolean;
  safeRight: number;
}) {
  const [hover, setHover] = useState<{ label: string; chord: string } | null>(null);
  const input = useRef<NodeHandle | null>(null);
  const comment = useRef("");
  const draft = controls.draft;
  useEffect(() => {
    comment.current = "";
    if (draft) input.current?.focus();
    setHover(null);
  }, [draft?.id]);
  const rem = layout.rem;
  const wide = layout.width - safeRight > 31 * rem;
  const compact = layout.width - safeRight < 19 * rem;
  const tip = (label: string, command?: CommandId) => ({
    label,
    chord: command ? shortcutText(controls.shortcut(command)) : "",
  });
  function keycap(chord: string) {
    return (
      chord && (
        <Text
          style={{
            fontSize: rem * 0.7,
            color: theme.muted,
            background: theme.field,
            cornerRadius: rem * 0.22,
            padding: { left: rem * 0.24, right: rem * 0.24 },
            wrap: false,
            selectable: false,
          }}
        >
          {chord}
        </Text>
      )
    );
  }
  function button(
    icon: IconName,
    label: string,
    act: () => void,
    options: { command?: CommandId; enabled?: boolean; text?: string; active?: boolean } = {},
  ) {
    const hint = tip(label, options.command);
    const color = options.enabled === false ? theme.disabled : options.active ? theme.accent : theme.fg;
    return (
      <Box
        onMouseEnter={() => setHover(hint)}
        onMouseLeave={() => setHover(null)}
        onClick={options.enabled === false ? undefined : act}
        style={{
          height: rem * 1.7,
          padding: { left: rem * 0.38, right: rem * 0.38 },
          gap: rem * 0.32,
          alignItems: "center",
          flexShrink: 0,
          cornerRadius: rem * 0.38,
          background: options.active ? theme.field : undefined,
          hoverBackground: theme.hover,
        }}
      >
        <Icon icon={icon} size={rem} color={color} />
        {options.text && (
          <Text style={{ color, fontSize: rem * 0.82, wrap: false, selectable: false }}>{options.text}</Text>
        )}
      </Box>
    );
  }
  const field = {
    flexGrow: 1,
    flexBasis: 0,
    height: rem * 1.65,
    alignItems: "center" as const,
    overflow: "hidden" as const,
    cornerRadius: rem * 0.38,
    background: theme.field,
    border: { width: 1, color: theme.fieldBorder },
    gap: rem * 0.35,
    padding: { left: rem * 0.48, right: rem * 0.48 },
  };
  const hint = hover ?? tip(selecting ? "Click an element to comment" : "Select an element", "grab.toggle");
  return (
    <Box
      style={{
        flexShrink: 0,
        height: layout.toolbarHeight,
        flexDirection: "column",
        justifyContent: "center",
        background: theme.overlay,
        border: { bottom: [1, theme.hairline] },
        padding: { left: rem * 0.35, right: rem * 0.35 + safeRight },
        overflow: "hidden",
      }}
    >
      <Box style={{ height: rem * 1.9, alignItems: "center", gap: rem * 0.15 }}>
        {draft ? (
          <>
            <Icon icon="pen" color={theme.accent} size={rem} />
            <Box style={field}>
              <Input
                key={draft.id}
                ref={input}
                autoFocus
                style={{ flexGrow: 1, flexBasis: 0, fontSize: rem * 0.9, wrap: false }}
                caretColor={theme.accent}
                selectionColor={theme.selection}
                onChange={(text) => {
                  comment.current = text;
                }}
                onSubmit={controls.submit}
              />
            </Box>
            {button("arrow", "Send comment", () => controls.submit(comment.current), {
              enabled: !draft.sending,
              text: draft.sending ? "Sending…" : "Send ↵",
            })}
            {button("close", "Discard comment", controls.cancel, { enabled: !draft.sending })}
          </>
        ) : (
          <>
            {!compact && button("back", "Back", actions.back, { command: "page.back", enabled: state.canGoBack })}
            {!compact &&
              button("forward", "Forward", actions.forward, {
                command: "page.forward",
                enabled: state.canGoForward,
              })}
            {button("reload", "Reload page", actions.reload, { command: "page.reload" })}
            {tabs.length > 1 ? (
              <TabStrip
                tabs={tabs}
                actions={actions}
                rem={rem}
                width={Math.max(rem * 3, layout.width - safeRight - rem * 12)}
                url={state.url}
                theme={theme}
                scroll={scroll}
              />
            ) : (
              <Box
                style={field}
                onClick={actions.urlEdit}
                onMouseEnter={() => setHover(tip("Edit address", "url.edit"))}
                onMouseLeave={() => setHover(null)}
              >
                <Icon icon="search" color={theme.muted} size={rem * 0.8} />
                <Text
                  style={{
                    flexGrow: 1,
                    flexBasis: 0,
                    wrap: false,
                    color: theme.fg,
                    fontSize: rem * 0.85,
                    selectable: false,
                  }}
                >
                  {state.url || "Open a URL…"}
                </Text>
                {wide && keycap(tip("", "url.edit").chord)}
              </Box>
            )}
            {tabs.length < 2 && !compact && button("plus", "New tab", actions.tabNew, { command: "tab.new" })}
            {button("select", "Select an element", actions.grab, {
              command: "grab.toggle",
              active: selecting,
              text: wide ? "Select" : undefined,
            })}
            {button("more", "Browser options", actions.tabMenu)}
          </>
        )}
      </Box>
      <Box style={{ height: rem, alignItems: "center", gap: rem * 0.38, overflow: "hidden" }}>
        <Text style={{ color: theme.accent, fontSize: rem * 0.66, selectable: false, wrap: false }}>
          {controls.destination}
        </Text>
        <Text
          style={{
            color: draft?.error ? theme.red : theme.muted,
            fontSize: rem * 0.72,
            wrap: false,
            selectable: false,
          }}
        >
          {draft ? draft.error || `Comment · ${draft.selection.replace(/\s+/g, " ").slice(0, 70)}` : hint.label}
        </Text>
        {!draft && keycap(hint.chord)}
      </Box>
    </Box>
  );
}
