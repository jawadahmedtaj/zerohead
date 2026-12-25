import { ArrowLeft, ArrowRight, Building2 } from "lucide-react";
import { useState } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { useApi } from "../api/provider";
import { hasBotChats, hasPersonalSkills, hasChatWriter, hasTemplates } from "../api/serverInfo";
import { FirstStartForm } from "../components/FirstStartForm";
import { NewCompanyFlow, type TabMode } from "../components/NewCompanyFlow";
import { WorkspaceBar } from "../components/WorkspaceBar";
import { Button, Card } from "../components/ui";
import { endFirstStart, useFirstStart } from "../lib/firstStart";
import { listRouteForDetailPath } from "../lib/routes";

const linkClass =
  "inline-flex min-h-11 items-center gap-1.5 text-sm text-[var(--text-secondary)] hover:text-[var(--text)] cursor-pointer";

export function FirstCompanyPage() {
  const { setActiveCompanyId, connection, isRemote, activeRemote, selectComputer } = useApi();
  const location = useLocation();
  const navigate = useNavigate();
  // From level 73 the first screen makes a bot too (`plan/51` §3). The rest is one press away.
  const bots = hasBotChats(connection.server);
  const [other, setOther] = useState<TabMode | null>(null);
  const halfMade = useFirstStart().company_id !== undefined;

  function handleSwitchBack() {
    selectComputer(null);
    const listRoute = listRouteForDetailPath(location.pathname);
    if (listRoute) {
      void navigate(listRoute);
    }
  }

  const switchBack = isRemote ? (
    <div className="flex items-center justify-between gap-2 text-xs text-[var(--text-muted)]">
      <span>On {activeRemote?.name ?? connection.remote?.name ?? "another computer"}</span>
      <Button size="sm" variant="secondary" onClick={handleSwitchBack}>
        <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
        Switch back to This computer
      </Button>
    </div>
  ) : null;

  if (bots && !other) {
    const choose = (tab: TabMode, label: string) => (
      <button type="button" className={linkClass} onClick={() => setOther(tab)}>{label}</button>
    );
    return (
      <div className="flex min-h-dvh flex-col bg-[var(--bg)]">
        <WorkspaceBar companyId={null} companyName={undefined} navigation={[]} agents={[]} tasks={[]} />
        <main className="first-start">
          <FirstStartForm />
          {halfMade ? null : (
            <div className="first-other" role="group" aria-label="Other ways to start">
              {choose("blank", "Only a company")}
              {hasTemplates(connection.server) ? (
                <>
                  {choose("template", "Use a template")}
                  {choose("import", "Import a company")}
                </>
              ) : null}
            </div>
          )}
          <nav className="first-other" aria-label="Without a company">
            {hasPersonalSkills(connection.server) ? <Link to="/skills" className={linkClass}>Skills</Link> : null}
            <Link to="/settings" className={linkClass}>Settings</Link>
            {hasChatWriter(connection.server) && <Link to="/chat" className={linkClass}>Just chat without a company</Link>}
          </nav>
          {switchBack}
        </main>
      </div>
    );
  }

  return (
    <div className="flex min-h-dvh flex-col bg-[var(--bg)]">
      <WorkspaceBar
        companyId={null}
        companyName={undefined}
        navigation={[]}
        agents={[]}
        tasks={[]}
      />
      <div className="flex flex-1 items-center justify-center px-4 py-8">
        <div className="w-full max-w-lg space-y-4">
        <div className="flex items-center gap-2.5">
          <span className="flex h-9 w-9 items-center justify-center rounded-xl bg-[var(--accent-solid)] text-base font-bold text-[var(--accent-solid-text)]">
            z
          </span>
          <div>
            <h1 className="text-lg font-semibold text-[var(--text)]">
              Welcome to zerohead
            </h1>
            <p className="text-xs text-[var(--text-muted)]">
              {connection.device
                ? `Connected as ${connection.device.name}`
                : "Connected"}
            </p>
          </div>
        </div>

        <Card className="p-5">
          <div className="mb-4 flex items-center gap-2.5">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--accent-soft)] text-[var(--accent-text)]">
              <Building2 className="h-5 w-5" aria-hidden="true" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-[var(--text)]">
                Create your first company
              </h2>
              <p className="text-xs text-[var(--text-muted)]">
                {hasTemplates(connection.server)
                  ? "Start blank, pick a starter template, or import a portable bundle."
                  : "Create a company to organize your agents, tasks, and projects."}
              </p>
            </div>
          </div>

          <NewCompanyFlow
            initialTab={other ?? "blank"}
            onCreated={(id) => {
              endFirstStart();
              setActiveCompanyId(id);
            }}
          />
        </Card>

        {bots ? (
          <button type="button" className={linkClass} onClick={() => setOther(null)}>
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
            Start with a bot
          </button>
        ) : null}

        {hasChatWriter(connection.server) || hasPersonalSkills(connection.server) ? (
          <div className="flex flex-wrap items-center justify-center gap-x-5">
            {hasPersonalSkills(connection.server) && <Link to="/skills" className="inline-flex min-h-11 items-center gap-1.5 text-sm text-[var(--text-secondary)] hover:text-[var(--text)]">
              Personal skills <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </Link>}
            {hasChatWriter(connection.server) && <Link
              to="/chat"
              className="inline-flex items-center gap-1.5 text-sm text-[var(--text-secondary)] hover:text-[var(--text)] transition-colors"
            >
              Just chat without a company
              <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </Link>}
          </div>
        ) : null}

        {switchBack}
        </div>
      </div>
    </div>
  );
}
