import { useEffect, useState } from "react";
import { useRouteError } from "react-router";
import { loadNewestApp } from "../lib/pwa";
import { appAnswers, isMissingFile, takeReload } from "../lib/staleApp";
import { ErrorState, LoadingState } from "./ui";

type Step = "loading" | "failed" | "unreachable";

/**
 * What a screen shows when it cannot be drawn. A file that an update took away loads the page again
 * by itself, once. Anything else waits for a press.
 */
export function RouteError({ reload = () => window.location.reload() }: { reload?: () => void }) {
  const missing = isMissingFile(useRouteError());
  const [step, setStep] = useState<Step>(missing ? "loading" : "failed");

  useEffect(() => {
    if (!missing) return;
    let left = false;
    void appAnswers().then((answers) => {
      if (left) return;
      if (!answers) setStep("unreachable");
      else if (takeReload()) reload();
      else setStep("failed");
    });
    return () => {
      left = true;
    };
    // Once for each failure: `reload` is a new function at every render.
  }, [missing]);

  if (step === "loading") return <LoadingState label="Loading the newest version…" />;

  const retry = async () => {
    setStep("loading");
    if (await appAnswers()) await loadNewestApp(reload);
    else setStep("unreachable");
  };
  return (
    <div className="mx-auto w-full max-w-md p-4">
      <ErrorState
        title="This screen did not open"
        message={
          step === "unreachable"
            ? "zerohead is not answering. It may be restarting. Try again in a moment."
            : "Try again to load the newest version of zerohead."
        }
        onRetry={() => void retry()}
      />
    </div>
  );
}
