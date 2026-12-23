import {
  useEffect,
  useLayoutEffect,
  useId,
  useRef,
  useState,
  type ChangeEvent,
  type TextareaHTMLAttributes,
  type KeyboardEvent,
} from "react";
import { useSkills, useSlashCatalog } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasSlashDispatch } from "../../api/serverInfo";
import type { Agent, CompanyId, SlashCatalogParams, SlashEntry } from "../../api/types";
import { VoiceDictateButton } from "../voice/VoiceDictateButton";
import { commandName, filterCommands, SlashMenu } from "./SlashMenu";
import { SlashSubPicker, usePickerOptions } from "./SlashSubPicker";
import "../../styles/slash.css";

/** A `/query` typed at the caret inside other text. `end` reaches past the caret for old tokens. */
interface InlineToken {
  text: string;
  start: number;
  caret: number;
  end: number;
  whole: boolean;
}

function inlineToken(
  text: string,
  caret: number,
  previous: string,
  open: InlineToken | null,
): InlineToken | null {
  const match = /(?:^|\s)\/([^/\s]*)$/.exec(text.slice(0, caret));
  if (!match) return null;
  const start = caret - match[1]!.length - 1;
  const existed = previous.startsWith(text.slice(0, start + 1));
  const continuing =
    existed && open?.start === start && previous.slice(open.caret) === text.slice(caret);
  // Nothing on the right, or an edit to an existing command, is the leading command's own menu.
  if (start === 0 && (caret === text.length || (existed && !continuing))) return null;
  // A new slash keeps the word it touches as prose. Returning to an old token edits all of it.
  const whole = continuing ? open.whole : existed;
  const right = /^\S*/.exec(text.slice(caret))![0];
  if (right.includes("/")) return null;
  return { text, start, caret, whole, end: whole ? caret + right.length : caret };
}

interface Props extends Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "value" | "onChange"> {
  context: SlashCatalogParams;
  /** Optional explicit company scope for voice dictation (defaults to `context.company_id`). */
  voiceCompanyId?: CompanyId | null;
  /** Hide the inline voice dictation button when a parent renders its own. */
  hideVoice?: boolean;
  model?: string | null;
  agent?: Agent | null;
  value: string;
  onValueChange: (value: string) => void;
  onRun: (value: string) => void;
  onSubmissionBlocked?: (blocked: boolean) => void;
}

export function SlashComposer(props: Props) {
  const { connection } = useApi();
  if (hasSlashDispatch(connection.server)) return <CommandField {...props} />;
  return <PlainField {...props} />;
}

function PlainField({
  context,
  voiceCompanyId,
  hideVoice,
  agent: _agent,
  model: _model,
  value,
  onRun: _onRun,
  onValueChange,
  onSubmissionBlocked: _onSubmissionBlocked,
  ...input
}: Props) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const companyId = voiceCompanyId !== undefined ? voiceCompanyId : context.company_id;
  return (
    <div className="slash-field">
      <textarea
        {...input}
        ref={ref}
        value={value}
        onChange={(e) => onValueChange(e.target.value)}
      />
      {!hideVoice ? (
        <VoiceDictateButton
          inputRef={ref}
          value={value}
          onChange={onValueChange}
          companyId={companyId}
          disabled={Boolean(input.disabled || input.readOnly)}
          label="Dictate"
        />
      ) : null}
    </div>
  );
}

function CommandField({
  context,
  voiceCompanyId,
  hideVoice,
  agent,
  model,
  value,
  onValueChange,
  onRun,
  onSubmissionBlocked,
  onKeyDown,
  onSelect,
  ...input
}: Props) {
  const catalog = useSlashCatalog(context);
  const dock = context.surface === "home_dock";
  const skills = useSkills(dock ? (context.company_id ?? null) : null, { include_external: true });
  const config = agent?.adapter_config;
  const configured =
    config && typeof config === "object" && "model" in config ? config.model : null;
  const options = usePickerOptions(
    agent?.adapter ?? context.adapter,
    model ?? (typeof configured === "string" ? configured : null),
  );
  const id = useId();
  const ref = useRef<HTMLTextAreaElement>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [selection, setSelection] = useState<number | null>(null);
  const [chosen, setChosen] = useState<SlashEntry>();
  const [token, setToken] = useState<InlineToken | null>(null);
  const mutedStart = useRef<number | null>(null);
  const nextCaret = useRef<number | null>(null);
  const match = /^\/([^/\s]*)(?:\s([\s\S]*))?$/.exec(value);
  const name = match?.[1] ?? "";
  const args = match?.[2];
  const entries = (catalog.data ?? []).filter((e) => !dock || e.kind === "skill");
  const exact = entries.find((e) => commandName(e) === name || e.qualified_name === name);
  // Inside other text only skills are offered, and never while a command already leads.
  const inline = token?.text === value && (token.start === 0 || !exact) ? token : null;
  const picker = !inline && args !== undefined ? exact?.picker : undefined;
  const query = inline ? value.slice(inline.start + 1, inline.end) : name;
  const groups = inline
    ? filterCommands(
        entries.filter((e) => e.kind === "skill"),
        query,
      )
    : match && args === undefined
      ? filterCommands(entries, name)
      : [];
  const commands = groups.flatMap((group) => group.entries);
  const choices = picker
    ? (options[picker] ?? []).filter((o) =>
        (o.label + " " + o.value).toLowerCase().includes(args!.toLowerCase()),
      )
    : [];
  const count = picker ? choices.length : commands.length;
  const preferred = picker
    ? choices.findIndex((c) => c.value === args)
    : commands.findIndex((e) => commandName(e) === query);
  const active = selection !== null && selection < count ? selection : Math.max(0, preferred);

  // Keep an explicitly chosen skill bound to its original scope across assignee changes.
  const selected = chosen && commandName(chosen) === name ? chosen : undefined;
  const scoped =
    dock &&
    !!name &&
    (skills.data ?? []).some(
      (s) =>
        (s.team_id || s.applies_to.agents.length || s.applies_to.teams.length) &&
        (s.slash === name || name.endsWith(":" + s.slash)),
    );
  const unavailable =
    dock &&
    (selected
      ? selected.skill_path !== exact?.skill_path || selected.skill_scope !== exact?.skill_scope
      : scoped && !exact);
  const blocked = unavailable || (dock && !!name && catalog.isPending);
  useLayoutEffect(() => {
    onSubmissionBlocked?.(blocked);
  }, [blocked, onSubmissionBlocked]);

  const open =
    count > 0 && !unavailable && dismissed !== value && !input.disabled && !input.readOnly;
  useEffect(() => {
    if (open) document.getElementById(id + active)?.scrollIntoView?.({ block: "nearest" });
  }, [id, active, open, picker]);

  useLayoutEffect(() => {
    if (nextCaret.current === null) return;
    ref.current?.setSelectionRange(nextCaret.current, nextCaret.current);
    nextCaret.current = null;
  }, [value]);

  function type(e: ChangeEvent<HTMLTextAreaElement>) {
    const text = e.target.value;
    change(text);
    if (/^insertFrom(Paste|Drop)/.test((e.nativeEvent as InputEvent).inputType ?? "")) return;
    const next = inlineToken(text, e.target.selectionStart, value, token);
    if (!next) return;
    // A dismissed slash stays literal until it is removed and typed again.
    const muted =
      mutedStart.current === next.start && value.startsWith(text.slice(0, next.start + 1));
    if (muted) return;
    mutedStart.current = null;
    setToken(next);
  }

  function dismiss() {
    if (inline) mutedStart.current = inline.start;
    setDismissed(value);
  }

  function change(text: string) {
    setToken(null);
    setSelection(null);
    setDismissed(null);
    if (chosen && !text.startsWith("/" + commandName(chosen))) setChosen(undefined);
    onValueChange(text);
  }

  function choose(index: number, tab = false) {
    ref.current?.focus();
    if (picker) {
      const text = "/" + name + " " + choices[index]!.value;
      change(text);
      setDismissed(text);
      return;
    }
    const entry = commands[index]!;
    const text = "/" + commandName(entry);
    if (inline) {
      const before = value.slice(0, inline.start);
      let after = value.slice(inline.end);
      if (before.endsWith(" ") && after.startsWith(" ")) after = after.slice(1);
      change(text + " " + before + after);
      nextCaret.current = text.length + 1 + before.length;
      setChosen(entry);
      return;
    }
    if (!tab && !entry.picker && entry.runs_without_args) {
      setDismissed(value);
      onRun(text);
    } else {
      change(text + " ");
      setChosen(entry);
    }
  }

  function keyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (input.readOnly || e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (!open || e.metaKey || e.altKey || e.shiftKey) return onKeyDown?.(e);
    const key = e.key.toLowerCase();
    const move =
      key === "arrowdown" || (e.ctrlKey && key === "n")
        ? 1
        : key === "arrowup" || (e.ctrlKey && key === "p")
          ? -1
          : 0;
    if (move) setSelection((active + move + count) % count);
    else if (key === "escape") dismiss();
    else if (key === "enter" || key === "tab") choose(active, key === "tab");
    else return onKeyDown?.(e);
    e.preventDefault();
    e.stopPropagation();
  }

  return (
    <div className="slash-field">
      {unavailable && !catalog.isPending && (
        <div className="slash-warning" role="alert">
          This assignee cannot reach the selected skill. Choose another assignee or skill.
        </div>
      )}
      {open &&
        (picker ? (
          <SlashSubPicker
            id={id}
            picker={picker}
            active={active}
            options={choices}
            choose={choose}
          />
        ) : (
          <SlashMenu id={id} active={active} options={groups} choose={choose} />
        ))}
      <textarea
        {...input}
        ref={ref}
        value={value}
        onChange={type}
        onSelect={(e) => {
          const { selectionStart, selectionEnd } = e.currentTarget;
          if (token && (selectionStart !== token.caret || selectionEnd !== token.caret))
            setToken(null);
          onSelect?.(e);
        }}
        onKeyDown={keyDown}
        role="combobox"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-autocomplete="list"
        aria-controls={open ? id : undefined}
        aria-activedescendant={open ? id + active : undefined}
        onBlur={(e) => {
          if (!e.currentTarget.parentElement?.contains(e.relatedTarget)) setDismissed(value);
        }}
      />
      {!hideVoice ? (
        <VoiceDictateButton
          inputRef={ref}
          value={value}
          onChange={change}
          companyId={voiceCompanyId !== undefined ? voiceCompanyId : context.company_id}
          disabled={Boolean(input.disabled || input.readOnly)}
          label="Dictate"
        />
      ) : null}
    </div>
  );
}
