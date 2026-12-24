import { useRef, useState } from "react";
import { useReloadBotFiles, useResolveBotFile } from "../../api/botFiles";
import { isApiError, type BotFileDecision, type BotFilesView, type CompanyId } from "../../api/types";
import {
  fileOf,
  fileQuestions,
  sameQuestion,
  SOUL_FILE,
  textDiff,
  unusableWords,
  type FileQuestion,
} from "../../lib/botFiles";
import { formatErrorMessage } from "../../lib/errors";
import { PlainDiff } from "../memory/DiffView";
import { Sheet, SheetStub } from "../Sheet";
import { Facts } from "../ticket";
import { Button } from "../ui";

/**
 * One decision about an agent's file: use what is there or put the saved text back, or use or
 * ignore what the agent suggests. It keeps what was on the screen when it opened, because the
 * answer is about exactly that. When the computer says it changed since, the new state is shown
 * and has to be answered again.
 *
 * Mount it only while a question is open, with a `key` per question.
 */
export function BotFileSheet({
  companyId,
  agentName,
  view,
  question,
  onClose,
  onDecided,
}: {
  companyId: CompanyId;
  agentName: string;
  view: BotFilesView;
  question: FileQuestion;
  onClose: () => void;
  /** The decision was saved; the message says what holds now. */
  onDecided: (message: string) => void;
}) {
  const [shown, setShown] = useState(view);
  const [changed, setChanged] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // One press, one call: `busy` arrives a render late.
  const sending = useRef(false);
  const resolve = useResolveBotFile();
  const reload = useReloadBotFiles();

  const { path } = question;
  const file = fileOf(shown, path);
  // The question may have turned into another one about the same file: changed, then deleted.
  const open = fileQuestions(shown).filter((q) => q.path === path);
  const now =
    open.find((q) => sameQuestion(q, question)) ??
    open.find((q) => (q.kind === "suggested") === (question.kind === "suggested")) ??
    null;
  const soul = path === SOUL_FILE;

  async function lookAgain() {
    try {
      setShown(await reload.mutateAsync({ company_id: companyId, agent_id: shown.agent_id }));
      setChanged(true);
    } catch (err) {
      setError(formatErrorMessage(err, "The files could not be loaded again. Try again."));
    }
  }

  async function run(action: () => Promise<void>) {
    if (sending.current) return;
    sending.current = true;
    setBusy(true);
    setError(null);
    setChanged(false);
    await action();
    sending.current = false;
    setBusy(false);
  }

  const decide = (decision: BotFileDecision) =>
    run(async () => {
      const review = now?.kind === "suggested" ? file?.proposal?.review_id : file?.review_id;
      if (!now || !review) return;
      try {
        await resolve.mutateAsync({
          company_id: companyId,
          agent_id: shown.agent_id,
          review_id: review,
          expected_revision: shown.revision,
          ...(now.kind !== "suggested" && file?.observed_hash ? { observed_hash: file.observed_hash } : {}),
          decision,
        });
        onDecided(decidedWords(agentName, path, now, decision));
      } catch (err) {
        if (isApiError(err) && err.code === "conflict") await lookAgain();
        else setError(formatErrorMessage(err, "Could not save your decision."));
      }
    });

  const out = (label: string) => (
    <Button variant="ghost" autoFocus disabled={busy} onClick={onClose}>
      {label}
    </Button>
  );
  const button = (label: string, decision: BotFileDecision, main = true) => (
    <Button variant={main ? "primary" : "secondary"} disabled={busy} onClick={() => void decide(decision)}>
      {label}
    </Button>
  );

  return (
    <Sheet
      open
      busy={busy}
      size="lg"
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      title={titleWords(agentName, path, (now ?? question).kind)}
      description={
        soul
          ? `${agentName}'s instructions, read in every run.`
          : `What ${agentName} always remembers, read in every run.`
      }
    >
      <div role="status">
        {changed ? (
          <p className="tk-say">
            <b>{now ? "This changed in the meantime. Here is how it is now." : "This changed in the meantime."}</b>
          </p>
        ) : null}
      </div>

      {!now || !file ? (
        <>
          <p className="tk-say">Nothing about {path} waits for you any more. Your answer changed nothing.</p>
          <SheetStub error={error} out={out("Close")} />
        </>
      ) : now.kind === "suggested" ? (
        <>
          {file.proposal?.message.trim() ? (
            <Facts facts={[{ label: "Why", value: file.proposal.message.trim(), long: true }]} />
          ) : null}
          <Difference
            diff={textDiff(file.approved, file.proposal?.text ?? "")}
            label={`What ${agentName} wants to change in ${path}`}
            legend={`− is taken out, + is added. ${agentName} uses the new text only after you say so.`}
          />
          <SheetStub error={error} out={out("Not now")} more={button("Ignore", "ignore", false)}>
            {button("Use it", "use")}
          </SheetStub>
        </>
      ) : now.kind === "deleted" ? (
        <>
          <p className="tk-say">
            The file is gone from the computer. {agentName} keeps using the saved text until you decide.
          </p>
          <p className="tk-note">
            Put it back writes the saved text again. Leave it empty means {agentName} has no{" "}
            {soul ? "instructions" : "notes"} from its next run on.
          </p>
          <SheetStub error={error} out={out("Not now")} more={button("Leave it empty", "use", false)}>
            {button("Put it back", "restore")}
          </SheetStub>
        </>
      ) : now.kind === "unusable" ? (
        <>
          <p className="tk-say">
            {unusableWords(file)} {agentName} keeps using the saved text.
          </p>
          {file.observed_hash ? (
            <SheetStub error={error} out={out("Not now")}>
              {button("Put it back", "restore")}
            </SheetStub>
          ) : (
            <>
              <p className="tk-note">
                zerohead cannot replace it. Move it away on the computer, then look again.
              </p>
              <SheetStub error={error} out={out("Not now")}>
                <Button disabled={busy} onClick={() => void run(lookAgain)}>
                  Look again
                </Button>
              </SheetStub>
            </>
          )}
        </>
      ) : (
        <>
          {file.diff || file.observed !== undefined ? (
            <Difference
              diff={file.diff ?? textDiff(file.approved, file.observed ?? "")}
              label={`What changed in ${path}`}
              legend={`− is what ${agentName} uses now, + is what the file holds. Put it back writes the saved text over the file.`}
            />
          ) : (
            <p className="tk-say">
              The change is too long to show here. Open {path} on the computer before you decide.
            </p>
          )}
          <SheetStub error={error} out={out("Not now")} more={button("Put it back", "restore", false)}>
            {button("Use it", "use")}
          </SheetStub>
        </>
      )}
    </Sheet>
  );
}

function Difference({ diff, label, legend }: { diff: string; label: string; legend: string }) {
  return (
    <>
      <PlainDiff diff={diff} label={label} />
      <p className="tk-note">{legend}</p>
    </>
  );
}

function titleWords(name: string, path: string, kind: FileQuestion["kind"]): string {
  switch (kind) {
    case "changed":
      return `${name}'s ${path} was changed`;
    case "deleted":
      return `${name}'s ${path} was deleted`;
    case "unusable":
      return `${name}'s ${path} cannot be read`;
    case "suggested":
      return `${name} suggests a change to ${path}`;
  }
}

function decidedWords(name: string, path: string, { kind }: FileQuestion, decision: BotFileDecision): string {
  if (decision === "ignore") return `The suggestion for ${path} is gone. Nothing changed.`;
  if (decision === "restore") return `The saved text is back in ${path}.`;
  if (kind === "deleted") return `${path} is empty now.`;
  return `${name} uses the new ${path} from its next run on.`;
}
