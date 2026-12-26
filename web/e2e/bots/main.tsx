import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router";
import { BotPanel, type PanelFold } from "../../src/components/bots/BotPanel";
import { ChatSearch } from "../../src/components/bots/ChatSearch";
import { BotRail } from "../../src/components/bots/BotRail";
import { NewBotSheet } from "../../src/components/bots/NewBotSheet";
import type { Loadable, RailPlace } from "../../src/components/bots/types";
import {
  ADA_THREADS,
  ALL_THREADS,
  BOTS,
  FILES,
  MANY_BOTS,
  MANY_WORK,
  NOW,
  RESULTS,
  ROUTINES,
  SETTINGS,
  SPENDING,
  TOOLS,
  WORK,
} from "../../src/test/bots";
import { HITS } from "../../src/test/botChat";
import "../../src/styles/app.css";
import { TestChat } from "./chat";
import { TestHandoffs } from "./handoffs";
import "./page.css";

/*
 * The parts of Chats with made-up data, for the browser test and for looking at them. The address
 * says what to show: ?scene=list | many | empty | loading | failed, and &panel, &sheet=tools | none |
 * failed | loading, &folds with everything in the panel open, and &state= the agents' state. &chat= opens a chat beside the list (chat.tsx),
 * &handoffs= bots that ask each other (handoffs.tsx). It is not part of the app.
 */

const nonce = document.querySelector('meta[name="csp-nonce"]')?.getAttribute("content");
if (nonce) (window as unknown as { __webpack_nonce__?: string }).__webpack_nonce__ = nonce;

const params = new URLSearchParams(location.search);
const scene = params.get("scene") ?? "list";
document.documentElement.dataset.agentsState = params.get("state") ?? "needs";

function load<T>(ready: readonly T[]): Loadable<T> {
  if (scene === "loading" || scene === "failed") return scene;
  return scene === "empty" ? [] : ready;
}

function Page() {
  const many = scene === "many";
  // On a phone nothing is open beside the list. "many" still marks a thread, to show that it stays.
  const [current, setCurrent] = useState<RailPlace | undefined>(() => {
    if (many) return { to: "thread", agent_id: "ada", task_id: "t8" };
    return matchMedia("(max-width: 599.98px)").matches ? undefined : { to: "bot", agent_id: "ada" };
  });
  const [open, setOpen] = useState<string[]>([]);
  const [search, setSearch] = useState(params.get("search") ?? "");
  const [panel, setPanel] = useState(params.has("panel"));
  const [folds, setFolds] = useState<readonly PanelFold[]>(params.has("folds") ? ["closed", "files", "routines", "settings"] : []);
  const [sheet, setSheet] = useState(params.has("sheet"));
  const bots = many ? MANY_BOTS : BOTS;
  const tools = params.get("sheet");
  const hits = params.get("hits");
  return (
    <main className="page" data-panel={panel || undefined} data-chat={params.get("chat") || params.get("handoffs") || undefined}>
      <BotRail
        bots={scene === "list" || many ? bots : []}
        state={scene === "loading" || scene === "failed" ? scene : undefined}
        onRetry={() => {}}
        now={NOW}
        current={current}
        link={(place) => ({ href: `#${Object.values(place).join("/")}`, onPress: () => setCurrent(place) })}
        onView={() => {}}
        search={search}
        onSearch={setSearch}
        searchResults={
          hits ? (
            <ChatSearch
              search={search}
              hits={hits === "loading" || hits === "failed" ? hits : hits === "none" ? [] : HITS}
              now={NOW}
              link={(hit) => ({ href: `#${hit.task_id}/${hit.seq}` })}
              onRetry={() => {}}
              more={{ loading: false, onLoad: () => {} }}
            />
          ) : undefined
        }
        onNewBot={() => setSheet(true)}
        onNewThread={() => {}}
        needsYou={scene === "empty" ? 0 : 5}
        companies={[{ id: "acme", name: "Acme" }, { id: "personal", name: "Personal" }]}
        companyId="acme"
        onCompany={() => {}}
        openThreads={open}
        onToggleThreads={(id) => setOpen(open.includes(id) ? open.filter((x) => x !== id) : [...open, id])}
      />
      {params.has("handoffs") ? (
        <TestHandoffs />
      ) : params.has("chat") ? (
        <TestChat panel={panel} onPanel={() => setPanel(!panel)} />
      ) : (
        <section className="page-chat">
          <button type="button" className="btn" onClick={() => setPanel(!panel)}>Ada’s work and files</button>
        </section>
      )}
      {panel ? (
        <BotPanel
          botName="Ada"
          onClose={() => setPanel(false)}
          work={load(many ? MANY_WORK : WORK)}
          threads={load(many ? ALL_THREADS : ADA_THREADS)}
          threadLink={(thread) => ({ onPress: () => setCurrent({ to: "thread", agent_id: "ada", task_id: thread.task_id }) })}
          currentThreadId={current?.to === "thread" ? current.task_id : undefined}
          onNewThread={() => {}}
          archivedThreads={{ count: many ? 2 : 0, onPress: () => {} }}
          threadNotes={many ? { onPress: () => {} } : undefined}
          results={load(RESULTS)}
          files={load(FILES)}
          companyMemory={{ onPress: () => {} }}
          routines={load(ROUTINES)}
          spending={{ ...SPENDING, unpriced: many }}
          settings={SETTINGS}
          workspace={{ onPress: () => {} }}
          openFolds={folds}
          onToggleFold={(id) => setFolds(folds.includes(id) ? folds.filter((x) => x !== id) : [...folds, id])}
          onRetry={() => {}}
        />
      ) : null}
      <NewBotSheet
        open={sheet}
        onOpenChange={setSheet}
        tools={tools === "none" ? [] : tools === "failed" || tools === "loading" ? tools : TOOLS}
        onRetryTools={() => {}}
        agentTools={{ href: "#agent-tools" }}
        onCreate={async () => {}}
      />
    </main>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <MemoryRouter>
      <Page />
    </MemoryRouter>
  </StrictMode>,
);
