import { createContext, useContext, useRef, useState, type ReactNode } from "react";
import { BotTranscript } from "../../src/components/bots/BotTranscript";
import { ChatComposer } from "../../src/components/bots/ChatComposer";
import { ChatHead } from "../../src/components/bots/ChatHead";
import type { ChatEntry } from "../../src/components/bots/chatTypes";
import { HandoffCard, HandoffResult } from "../../src/components/bots/handoffs/HandoffCard";
import { HandoffPermission } from "../../src/components/bots/handoffs/HandoffPermission";
import type { AskedRow, AskedView, OutsideAction, Settled } from "../../src/components/bots/handoffs/handoffTypes";
import { LimitCard } from "../../src/components/bots/handoffs/LimitCard";
import { OutsideActionCard, OutsideDetails } from "../../src/components/bots/handoffs/OutsideActionCard";
import { StopWorkSheet } from "../../src/components/bots/handoffs/StopWorkSheet";
import { WorkDetail } from "../../src/components/bots/handoffs/WorkDetail";
import { Sheet, SheetStub } from "../../src/components/Sheet";
import { Button } from "../../src/components/ui";
import { HandoffsCard, type HandoffSettings } from "../../src/pages/settings/HandoffsCard";
import { longChat } from "../../src/test/botChat";
import {
  AGENT_NAMES,
  BRIEF,
  DONE_VIEW,
  DONE_WHEN,
  EVERY_STATE,
  GROUP,
  HANDOFF_SETTINGS,
  HARD_ROWS,
  HARD_VIEW,
  LONG_BRIEF,
  NOW,
  OUTSIDE,
  OUTSIDE_DEEP,
  REACH,
  RETURNED,
  asked,
  view,
} from "../../src/test/handoffs";
import "./handoffs.css";

/*
 * Bots that ask each other, on the test page: ?handoffs=flow | ask | script | states | group | hard |
 * limit | long | two | settings. With &open=work | needs | done | hard | asking | loading | failed for
 * the work beside the chat, &dialog=stop | approve, and for the settings &off, &paused, &none.
 * It plays the screen's part: it opens and closes, and keeps what was pressed in `window.handoffs`.
 */

const params = new URLSearchParams(location.search);
type OutsideAnswer = Settled<"approved" | "rejected" | "ended">;

declare global {
  interface Window {
    handoffs: { calls: unknown[] };
  }
}
window.handoffs = { calls: [] };
/** As slow as a computer that answers, so that a second press would be seen. */
const call = (what: unknown) => {
  window.handoffs.calls.push(what);
  return new Promise<void>((done) => setTimeout(done, 200));
};

const file = { id: "f", title: "price-list.pdf", go: { onPress: () => {} } };
const APPROVAL = EVERY_STATE.find((row) => row.id === "approval")!;
const VIEWS: Record<string, AskedView | "loading" | "failed"> = {
  work: view(),
  needs: view(APPROVAL),
  done: DONE_VIEW,
  hard: HARD_VIEW,
  asking: view({ state: "asking", wait: { for: "yes" }, story: [] }),
  loading: "loading",
  failed: "failed",
};

const say = (seq: number, kind: "owner" | "reply", body: string): ChatEntry =>
  kind === "owner" ? { seq, kind, created_at: NOW - 540_000, body } : { seq, kind, state: "done", created_at: NOW - 540_000, body, seconds: 6, steps: ["Looked at open work"], cost_e7: 200_000 };
const card = (seq: number): ChatEntry => ({ seq, kind: "card", created_at: NOW - 540_000 });
const OPENING = [say(1, "owner", "Are the prices on our site still right?"), say(2, "reply", "I’ll ask Bo to check every page. Keep talking to me while he works.")];
/** The line in the middle of a long chat. */
const LONG_AT = 60;

function entriesOf(scene: string): ChatEntry[] {
  switch (scene) {
    case "states":
      return EVERY_STATE.map((_, i) => card(i + 1));
    case "hard":
      return HARD_ROWS.map((_, i) => card(i + 1)).concat(card(9));
    case "long":
      return longChat(120).map((entry) => (entry.seq === LONG_AT ? card(LONG_AT) : entry));
    case "flow":
      return [...OPENING, card(3), say(4, "owner", "Meanwhile, what else is open this week?"), say(5, "reply", "Two things. Cy is building the launch page, and the launch email is planned for Friday."), card(6)];
    case "group":
      return [...OPENING, card(3), card(4)];
    default:
      return [...OPENING, card(3)];
  }
}

export function TestHandoffs() {
  const scene = params.get("handoffs")!;
  if (scene === "settings") return <TestSettings />;
  if (scene === "two") return <TwoPlaces />;
  return <TestChat scene={scene} />;
}

function TestChat({ scene }: { scene: string }) {
  const [entries] = useState(() => entriesOf(scene));
  const [open, setOpen] = useState(params.get("open"));
  const [stopping, setStopping] = useState(params.get("dialog") === "stop");
  const [approving, setApproving] = useState<OutsideAction | null>(params.get("dialog") === "approve" ? OUTSIDE : null);
  const [settled, setSettled] = useState<OutsideAnswer>();
  const [stopped, setStopped] = useState(false);
  const composer = useRef<HTMLDivElement>(null);
  const link = (place: { to: string }) => ({
    onPress: () => {
      window.handoffs.calls.push(place);
      if (place.to === "work") setOpen(scene === "flow" ? "needs" : "work");
    },
  });
  const onAct = (act: { do: string }) => (act.do === "stop" ? setStopping(true) : call(act));
  const line = (row: AskedRow, seq: number) => (
    <HandoffCard key={seq} bot="Ada" rows={[stopped ? { ...row, state: "stopped", wait: null } : row]} now={NOW} onAct={onAct} link={link} />
  );
  const outside = (inWork: boolean) => (
    <OutsideActionCard action={OUTSIDE} now={NOW} main={inWork || !open} settled={settled} onApprove={() => setApproving(OUTSIDE)} look={inWork ? undefined : link({ to: "work" })} />
  );
  const draw = (entry: ChatEntry): ReactNode => {
    switch (scene) {
      case "states":
        return line(EVERY_STATE[entry.seq - 1]!, entry.seq);
      case "hard":
        return entry.seq === 9 ? (
          <OutsideActionCard action={{ ...OUTSIDE_DEEP, title: HARD_VIEW.bot, bot: HARD_VIEW.bot }} now={NOW} onApprove={() => {}} />
        ) : (
          <HandoffCard bot="Ada" rows={HARD_ROWS.slice(0, entry.seq)} now={NOW} onAct={onAct} link={link} />
        );
      case "ask":
      case "script":
        return (
          <HandoffPermission
            asker="Ada"
            bot="Bo"
            kind={scene === "script" ? "script" : "bot"}
            brief={scene === "script" ? LONG_BRIEF : BRIEF}
            done_when={DONE_WHEN}
            files={[file]}
            now={NOW}
            main
            onAnswer={call}
          />
        );
      case "limit":
        return <LimitCard bot="Ada" others={["Bo", "Cy"]} runs={12} more={12} onContinue={() => call("continue")} onStop={() => setStopping(true)} />;
      case "group":
        return entry.seq === 3 ? (
          <HandoffCard bot="Ada" rows={GROUP} now={NOW} onAct={onAct} link={link} />
        ) : (
          <HandoffResult row={RETURNED} link={link} />
        );
      case "flow":
        return entry.seq === 3 ? line(settled ? asked({ seconds: 300 }) : APPROVAL, 3) : outside(false);
      default:
        return line(asked({ seconds: 240 }), entry.seq);
    }
  };
  const shown = open ? VIEWS[open] ?? VIEWS.work! : null;
  return (
    <Draw.Provider value={draw}>
      <section className="page-chat bot-chat" data-covered={open ? "" : undefined} aria-label="Chat with Ada">
        <ChatHead
          bot="Ada"
          state="needs"
          doing="Waiting for Bo"
          role="Lead"
          model={{ name: "Opus 5.6", effort: "High", onPress: () => {} }}
          onNewThread={() => {}}
          menu={() => []}
          panelOpen={false}
          onPanel={() => {}}
          onBack={() => {}}
        />
        <BotTranscript
          chatId={scene}
          bot="Ada"
          entries={entries}
          now={NOW}
          target={scene === "long" ? TARGET : undefined}
          onAct={() => {}}
          link={link}
          cards={(entry) => (entry.kind === "card" ? <Card entry={entry} /> : null)}
        />
        <ChatComposer ref={composer} bot="Ada" now={NOW} draft="" onDraft={() => {}} onSend={() => {}} plainSend onAct={() => {}} link={link} />
      </section>
      {shown ? (
        <WorkDetail
          view={settled && open === "needs" ? view({ seconds: 300 }) : shown}
          now={NOW}
          from="Ada’s chat"
          onBack={() => setOpen(null)}
          onRetry={() => {}}
          onAct={onAct}
          link={link}
          needs={open === "needs" ? outside(true) : undefined}
          task={{ onPress: () => {} }}
        />
      ) : null}
      <StopWorkSheet
        open={stopping}
        reach={REACH}
        onClose={() => setStopping(false)}
        onStop={async () => {
          await call("stop");
          setStopped(true);
        }}
      />
      <Confirmation action={approving} onClose={() => setApproving(null)} onDone={() => setSettled({ answer: "approved", at: NOW - 180_000 })} />
    </Draw.Provider>
  );
}
const TARGET = { seq: LONG_AT };

/** An entry is drawn once, so what changes on a card comes to it by itself. */
const Draw = createContext<(entry: ChatEntry) => ReactNode>(() => null);
const Card = ({ entry }: { entry: ChatEntry }) => useContext(Draw)(entry);

/** Stands in for the app's `ApproveSheet`, which asks the computer. */
function Confirmation({ action, onClose, onDone }: { action: OutsideAction | null; onClose: () => void; onDone: () => void }) {
  return action ? (
    <Sheet open onOpenChange={(open) => { if (!open) onClose(); }} title={action.title} description="This will call an outside tool">
      <OutsideDetails action={action} />
      <SheetStub out={<Button variant="ghost" autoFocus onClick={onClose}>Not now</Button>}>
        <Button variant="primary" onClick={() => void call("approve").then(() => { onDone(); onClose(); })}>Confirm approval</Button>
      </SheetStub>
    </Sheet>
  ) : null;
}

/** The same request in the chat and in Needs you. */
function TwoPlaces() {
  const [answered, setAnswered] = useState<string | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const place = (name: string) => (
    <section aria-label={name}>
      <h2>{name}</h2>
      <OutsideActionCard
        action={OUTSIDE}
        now={NOW}
        onApprove={() => setAsking(name)}
        settled={answered ? { answer: "approved", at: NOW - 180_000, ...(answered === name ? {} : { where: answered }) } : undefined}
      />
    </section>
  );
  return (
    <div className="page-chat page-two bot-transcript">
      {place("Ada’s chat")}
      {place("Needs you")}
      <Confirmation action={asking ? OUTSIDE : null} onClose={() => setAsking(null)} onDone={() => setAnswered(asking)} />
    </div>
  );
}

function TestSettings() {
  const [settings, setSettings] = useState<HandoffSettings>({
    ...HANDOFF_SETTINGS,
    ...(params.has("off") ? { mode: "off" as const } : {}),
    paused: params.has("paused"),
    pairs: params.has("none") ? [] : [...HANDOFF_SETTINGS.pairs, ...(params.has("long") ? [{ from_id: "long", to_id: "long" }] : [])],
  });
  const change = (next: Partial<HandoffSettings>) => call(next).then(() => setSettings((old) => ({ ...old, ...next })));
  return (
    <div className="page-chat page-settings">
      <div className="settings-cards">
        <HandoffsCard
          settings={settings}
          nameOf={(id) => AGENT_NAMES[id] ?? id}
          held={2}
          onMode={(mode) => change({ mode })}
          onPaused={(paused) => change({ paused })}
          onRemove={(pair) => change({ pairs: settings.pairs.filter((each) => each !== pair) })}
        />
      </div>
    </div>
  );
}
