import { pageIsNewest, takeReload } from "./staleApp";

export interface PwaUpdateState {
  needRefresh: boolean;
  applyUpdate: () => Promise<void>;
}

type Listener = (state: PwaUpdateState) => void;

let currentState: PwaUpdateState = {
  needRefresh: false,
  applyUpdate: async () => {
    window.location.reload();
  },
};

const listeners = new Set<Listener>();

function emit(): void {
  for (const listener of listeners) {
    listener(currentState);
  }
}

export function getPwaUpdateState(): PwaUpdateState {
  return currentState;
}

export function setPwaUpdateAvailable(applyUpdate: () => Promise<void>): void {
  currentState = { needRefresh: true, applyUpdate };
  emit();
}

export function dismissPwaUpdate(): void {
  if (!currentState.needRefresh) return;
  currentState = { ...currentState, needRefresh: false };
  emit();
}

export function resetPwaUpdateState(): void {
  currentState = {
    needRefresh: false,
    applyUpdate: async () => {
      window.location.reload();
    },
  };
  emit();
}

export function subscribePwaUpdate(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export interface RegisterServiceWorkerOptions {
  force?: boolean;
  reload?: () => void;
}

/** How long after it was opened a page nobody has touched may load again by itself. */
const JUST_OPENED_MS = 15_000;
const TOUCHES = ["pointerdown", "keydown", "wheel", "touchstart"] as const;

/**
 * Registers the generated Workbox service worker in production. A plain reload keeps the old worker,
 * and with it the old app, so a new one is taken like this: at once when this page is already the
 * newest, by loading again when the page was just opened and not touched, and otherwise by asking.
 */
export function registerServiceWorker(
  options: RegisterServiceWorkerOptions = {},
): () => void {
  if (
    (!options.force && !import.meta.env.PROD) ||
    typeof window === "undefined" ||
    !("serviceWorker" in navigator)
  ) {
    return () => {};
  }

  const reloadPage = options.reload ?? (() => window.location.reload());
  const openedAt = Date.now();
  let touched = false;
  let asked = false;
  let reloading = false;
  const reloadOnce = () => {
    if (reloading) return;
    reloading = true;
    reloadPage();
  };
  const onTouch = () => {
    touched = true;
  };
  for (const name of TOUCHES) {
    window.addEventListener(name, onTouch, { capture: true, passive: true });
  }

  const onControllerChange = () => {
    if (asked) return reloadOnce();
    // Another tab took the new worker. This one may hold unsent words, so it only offers.
    void pageIsNewest().then((newest) => {
      if (!newest) setPwaUpdateAvailable(async () => reloadOnce());
    });
  };
  navigator.serviceWorker.addEventListener("controllerchange", onControllerChange);

  const promptForWaiting = async (registration: ServiceWorkerRegistration) => {
    if (!registration.waiting) return;
    if (await pageIsNewest()) {
      registration.waiting?.postMessage({ type: "SKIP_WAITING" });
      return;
    }
    const apply = async () => {
      if (!registration.waiting) return reloadOnce();
      asked = true;
      registration.waiting.postMessage({ type: "SKIP_WAITING" });
    };
    if (!touched && Date.now() - openedAt < JUST_OPENED_MS && takeReload()) await apply();
    else setPwaUpdateAvailable(apply);
  };

  const register = () => {
    void navigator.serviceWorker
      .register("/sw.js", { scope: "/" })
      .then((registration) => {
        if (registration.waiting && navigator.serviceWorker.controller) {
          void promptForWaiting(registration);
        }
        registration.addEventListener("updatefound", () => {
          const installing = registration.installing;
          if (!installing) return;
          installing.addEventListener("statechange", () => {
            if (
              installing.state === "installed" &&
              navigator.serviceWorker.controller
            ) {
              void promptForWaiting(registration);
            }
          });
        });
      })
      .catch(() => {
        // Ignore registration failures in unsupported/restricted contexts
      });
  };

  if (document.readyState === "complete") register();
  else window.addEventListener("load", register, { once: true });
  return () => {
    window.removeEventListener("load", register);
    for (const name of TOUCHES) window.removeEventListener(name, onTouch, { capture: true });
    navigator.serviceWorker.removeEventListener("controllerchange", onControllerChange);
  };
}

/** Resolves on `event`, or after `ms` when it does not come. */
function eventOrTimeout(target: EventTarget, event: string, ms: number): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      target.removeEventListener(event, done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    target.addEventListener(event, done);
  });
}

/**
 * Loads the page again with the newest app, also when an older worker would answer with the old
 * one.
 */
export async function loadNewestApp(
  reload: () => void = () => window.location.reload(),
): Promise<void> {
  try {
    const registration = await navigator.serviceWorker?.getRegistration();
    if (registration) {
      await Promise.race([
        registration.update(),
        new Promise((resolve) => setTimeout(resolve, 10_000)),
      ]);
      const installing = registration.installing;
      if (installing) await eventOrTimeout(installing, "statechange", 10_000);
      const waiting = registration.waiting;
      if (waiting) {
        const changed = eventOrTimeout(navigator.serviceWorker, "controllerchange", 3_000);
        waiting.postMessage({ type: "SKIP_WAITING" });
        await changed;
      }
    }
  } catch {
    // No worker to update: loading the page again is all there is to do.
  }
  reload();
}
