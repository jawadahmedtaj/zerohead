import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { APP_SIGN_IN_API_LEVEL } from "../api/serverInfo";
import type { ComposioCliStatus, ComposioToolkit, Connector } from "../api/types";
import { ComposioCard } from "../components/ComposioCard";
import { SignInAgain } from "../components/connectors/signIn/SignInAgain";
import { connectorsToSignIn } from "../lib/appSignIn";
import { FakeAppSignIn, isFailure, SAID, signedInConnector } from "../test/appSignIn";
import { ADA, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { ConnectorDetailPage } from "./ConnectorDetailPage";
import { ConnectorsPage } from "./ConnectorsPage";

const place = vi.hoisted(() => ({ onComputer: true }));
vi.mock("../lib/appSignIn", async (original) => ({
  ...(await original<typeof import("../lib/appSignIn")>()),
  isOnComputer: () => place.onComputer,
}));

/** What a person who is no developer never has to read on the way to a connected app. */
const TECHNICAL = /\b(API|keys?|tokens?|OAuth|MCP|webhooks?|servers?|credentials?|slug)\b/i;

const ROUTES = [
  { index: true, element: <SignInAgain companyId="comp-1" connectorId="c-1" /> },
  { path: "connectors", element: <ConnectorsPage /> },
  { path: "connectors/:connectorId", element: <ConnectorDetailPage /> },
  { path: "settings/:section", element: <ComposioCard /> },
];

async function open(fake: FakeAppSignIn, entry = "/connectors", more: RpcHandlers = {}, serverApiLevel = APP_SIGN_IN_API_LEVEL) {
  const answers = Object.fromEntries(
    ["app_sign_in.apps", "app_sign_in.start", "app_sign_in.get", "app_sign_in.cancel", "connectors.list"].map((method) => [
      method,
      (params: Record<string, unknown>) => {
        try {
          return fake.answer(method, params);
        } catch (error) {
          throw isFailure(error) ? new RpcFailure(error.code, error.message) : error;
        }
      },
    ]),
  );
  const shell = await renderInShell({
    entry,
    routes: ROUTES,
    serverApiLevel,
    handlers: { "agents.list": () => ({ agents: [ADA] }), "bot_chats.list": () => NEVER_ANSWERED, ...answers, ...more },
  });
  fake.onEvent = (event, data) => void shell.emit(event, data);
  return { ...shell, user: userEvent.setup() };
}

const main = () => within(screen.getByRole("main"));
const dialog = () => screen.findByRole("dialog");
/** What is read without opening Advanced. */
function read(el: Element): string {
  const copy = el.cloneNode(true) as Element;
  copy.querySelectorAll("details").forEach((d) => d.remove());
  return copy.textContent ?? "";
}
const link = (name = "Sign in to Linear") => screen.findByRole("link", { name });
/** jsdom goes nowhere, so the press is only the click. */
async function press(user: ReturnType<typeof userEvent.setup>, el: HTMLElement) {
  el.addEventListener("click", (event) => event.preventDefault());
  await user.click(el);
}

let fake: FakeAppSignIn;
beforeEach(() => {
  fake = new FakeAppSignIn();
  place.onComputer = true;
  // jsdom has none, and Settings scrolls to the card an address names.
  Element.prototype.scrollIntoView ??= () => {};
});
afterEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  vi.restoreAllMocks();
});

describe("the list of apps", () => {
  it("has the apps zerohead signs in to first, then those through Composio, which say so", async () => {
    const { user } = await open(fake);
    const list = await main().findByRole("list", { name: "Apps to connect" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows.slice(0, 5).map((r) => within(r).getByRole("button").getAttribute("aria-label"))).toEqual([
      "Linear", "ClickUp", "Notion", "Granola", "Gmail",
    ]);
    expect(rows[0]).not.toHaveTextContent("Composio");
    for (const row of rows.slice(4)) expect(row).toHaveTextContent("Its data passes through Composio, another company.");
    expect(within(list).getByRole("button", { name: "Google Calendar" })).toBeInTheDocument();
    expect(read(screen.getByRole("main"))).not.toMatch(TECHNICAL);
    // Nothing is started by looking.
    expect(fake.asked("app_sign_in.start")).toHaveLength(0);

    await user.type(screen.getByRole("searchbox", { name: "Search apps" }), "meet");
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(2));
    expect(within(list).getByRole("button", { name: "Granola" })).toBeInTheDocument();
  });

  it("keeps the second way to an app, and any other server, under Advanced", async () => {
    const { user } = await open(fake);
    const list = await main().findByRole("list", { name: "Apps to connect" });
    expect(within(list).queryByText(/through Composio$/)).toBeNull();
    const more = main().getByRole("list", { name: "Other ways to connect", hidden: true });
    expect(more.closest("details")).not.toHaveAttribute("open");
    await user.click(screen.getByText("Advanced"));
    for (const name of ["Linear", "ClickUp", "Notion"]) {
      expect(within(more).getByRole("button", { name: `${name} through Composio` })).toBeInTheDocument();
    }
    await user.click(within(more).getByRole("button", { name: "Any other MCP server" }));
    const form = await dialog();
    expect(within(form).getByLabelText("Address")).toBeInTheDocument();
    expect(within(form).getByLabelText("Credential")).toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Back" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("keeps the rest of the page, and what is open in it, when the apps cannot be loaded", async () => {
    const { user, calls } = await open(fake, "/connectors", {
      "app_sign_in.apps": () => {
        throw new RpcFailure("internal", "no answer");
      },
    });
    expect(await main().findByText(/could not be loaded/)).toBeInTheDocument();
    await user.click(screen.getByText("Advanced"));
    const asked = () => calls.filter((c) => c.method === "app_sign_in.apps").length;
    const before = asked();
    // A new connector makes the list ask again, and it fails again.
    await act(async () => fake.onEvent("connector.created", { connector: signedInConnector("c-9", "x", "Slack") }));
    await waitFor(() => expect(asked()).toBeGreaterThan(before));
    expect(screen.getByText("Advanced").closest("details")).toHaveAttribute("open");
    expect(main().getByRole("button", { name: "Gmail" })).toBeInTheDocument();
  });

  it("is today's form on a computer that cannot sign in yet", async () => {
    const { calls, user } = await open(fake, "/connectors", {}, APP_SIGN_IN_API_LEVEL - 1);
    await user.click((await screen.findAllByRole("button", { name: "Add connector" }))[0]!);
    expect(await screen.findByRole("button", { name: "Add a custom server" })).toBeInTheDocument();
    expect(calls.some((c) => c.method.startsWith("app_sign_in"))).toBe(false);
  });

  it("puts what is signed out first, in amber, with its button", async () => {
    fake.connectors = [signedInConnector("c-0", "clickup", "ClickUp"), signedInConnector("c-1", "linear", "Linear")];
    fake.connectors[1]!.sign_in!.needs_sign_in = true;
    expect(connectorsToSignIn(fake.connectors)).toHaveLength(1);
    await open(fake);
    const rows = within(await main().findByRole("list", { name: "Connected apps" })).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("Signed out. Your bots cannot use it.");
    expect(within(rows[0]!).getByRole("button", { name: "Sign in to Linear again" })).toBeInTheDocument();
    // An app is in one place, also while it is signed out.
    const apps = main().getByRole("list", { name: "Apps to connect" });
    expect(within(apps).getAllByRole("listitem").slice(0, 3).map((r) => within(r).getByRole("button").getAttribute("aria-label"))).toEqual([
      "Notion", "Granola", "Gmail",
    ]);
    expect(within(apps).queryByRole("link")).toBeNull();
    expect(rows[1]).toHaveTextContent("Connected as Acme");
    expect(rows[1]).toHaveTextContent("Who may use it: All your bots");
    expect(within(rows[1]!).getByRole("link", { name: "ClickUp" })).toHaveAttribute("href", "/connectors/c-0");
  });

  it("finds a connected app by what it is for, and does not send the owner to Advanced for it", async () => {
    fake.connectors = [signedInConnector("c-1", "linear", "Linear")];
    const { user } = await open(fake);
    await main().findByRole("list", { name: "Connected apps" });
    for (const words of ["linear", "issues and projects"]) {
      await user.clear(screen.getByRole("searchbox", { name: "Search apps" }));
      await user.type(screen.getByRole("searchbox", { name: "Search apps" }), words);
      expect(await main().findByText(`Nothing more matches “${words}”.`)).toBeInTheDocument();
      expect(within(main().getByRole("list", { name: "Connected apps" })).getByRole("link", { name: "Linear" })).toBeInTheDocument();
      expect(screen.getByText("Advanced").closest("details")).not.toHaveAttribute("open");
    }
  });

  it("still says that it worked when an app is signed in to again from its line", async () => {
    fake.connectors = [signedInConnector("c-1", "linear", "Linear")];
    fake.connectors[0]!.sign_in!.needs_sign_in = true;
    const { user } = await open(fake);
    await user.click(await main().findByRole("button", { name: "Sign in to Linear again" }));
    await press(user, await link());
    await act(async () => void fake.finish());
    const box = await dialog();
    expect(await within(box).findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
    await user.click(within(box).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(main().queryByRole("button", { name: /again/ })).toBeNull();
  });
});

describe("the dialog of an app", () => {
  async function start(more?: RpcHandlers) {
    const shell = await open(fake, "/connectors", more);
    await shell.user.click(await main().findByRole("button", { name: "Linear" }));
    return { ...shell, box: await dialog() };
  }

  it("starts once by opening, so that its button is a real link, and ends connected", async () => {
    const logs = [vi.spyOn(console, "log"), vi.spyOn(console, "warn"), vi.spyOn(console, "error")];
    const { user, box, router } = await start();
    expect(box).toHaveTextContent("What your bots will be able to do");
    expect(box).toHaveTextContent("Create and change issues, after asking you.");
    const go = await link();
    expect(go).toHaveAttribute("href", fake.waiting.url);
    expect(go).toHaveAttribute("target", "_blank");
    expect(go).toHaveAttribute("rel", "noopener noreferrer");
    expect(read(box)).not.toMatch(TECHNICAL);
    expect(fake.asked("app_sign_in.start").map((c) => c.params)).toEqual([{ company_id: "comp-1", app_id: "linear" }]);

    await press(user, go);
    expect(await within(box).findByText(/Go on in the window that opened/)).toBeInTheDocument();
    expect(within(box).getByRole("link", { name: "Open the page again" })).toHaveAttribute("target", "_blank");
    expect(within(box).getByRole("status")).toHaveTextContent("Waiting for you to sign in to Linear");
    expect(within(box).getByRole("button", { name: "Cancel sign-in" })).toHaveFocus();
    // Only its ID is kept, and its address is nowhere to be read.
    expect(JSON.stringify([{ ...sessionStorage }, { ...localStorage }, router.state.location])).not.toContain("secret");
    expect(document.body.textContent).not.toContain("secret");

    await act(async () => void fake.finish());
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
    expect(within(box).getByRole("status")).toHaveTextContent("Linear is connected.");
    expect(box).toHaveTextContent("Your bots may read in it. They ask you before they change anything.");
    expect(box).toHaveTextContent("Acme");
    expect(box).toHaveTextContent("All your bots");
    expect(read(box)).not.toMatch(TECHNICAL);
    expect(within(box).getByRole("button", { name: "Done" })).toHaveFocus();
    await user.click(within(box).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fake.asked("app_sign_in.start")).toHaveLength(1);
    expect(fake.asked("app_sign_in.cancel")).toHaveLength(0);
    // It has moved up, and the focus with it.
    const line = within(await main().findByRole("list", { name: "Connected apps" })).getByRole("link", { name: "Linear" });
    await waitFor(() => expect(line).toHaveFocus());
    expect(within(main().getByRole("list", { name: "Apps to connect" })).queryByLabelText("Linear")).toBeNull();
    expect(sessionStorage.getItem("zerohead.app_sign_in")).toBeNull();
    expect(JSON.stringify(logs.map((l) => l.mock.calls))).not.toContain("secret");
  });

  it("takes the sign-in back when it is closed before the press, and not after it", async () => {
    const { user, box } = await start();
    await link();
    await user.click(within(box).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(fake.asked("app_sign_in.cancel")).toHaveLength(1));

    await user.click(main().getByRole("button", { name: "Linear" }));
    await press(user, await link());
    await user.click(await screen.findByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(async () => void (await new Promise((done) => setTimeout(done, 20))));
    expect(fake.asked("app_sign_in.cancel")).toHaveLength(1);
    expect(main().getByText("Waiting for you to sign in")).toBeInTheDocument();

    // Opened again it goes on, and when it is closed the page says that it worked.
    await user.click(main().getByRole("button", { name: "Linear" }));
    expect(await screen.findByText(/Go on in the window that opened/)).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await act(async () => void fake.finish());
    expect(await main().findByText("Linear is connected.")).toHaveAttribute("role", "status");
    expect(fake.asked("app_sign_in.start")).toHaveLength(2);
  });

  it("takes back a sign-in whose answer comes after the dialog was closed", async () => {
    let result: unknown;
    const { user, box, sockets } = await start({
      "app_sign_in.start": (params) => {
        result = fake.answer("app_sign_in.start", params);
        return NEVER_ANSWERED;
      },
    });
    await waitFor(() => expect(result).toBeDefined());
    expect(within(box).getByRole("button", { name: "Sign in to Linear" })).toBeDisabled();
    await user.click(within(box).getByRole("button", { name: "Cancel" }));
    const asked = sockets[0]!.sent.find((frame) => frame.method === "app_sign_in.start")!;
    await act(async () => sockets[0]!.replyOk(asked.id, result));
    await waitFor(() => expect(fake.asked("app_sign_in.cancel")).toHaveLength(1));
  });

  it("cancels a sign-in that waits, once", async () => {
    const { user } = await start();
    await press(user, await link());
    await user.click(await screen.findByRole("button", { name: "Cancel sign-in" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(fake.asked("app_sign_in.cancel")).toHaveLength(1);
  });

  it.each([
    ["refuse", undefined, "Nothing was changed, because access was not allowed in Linear."],
    ["refuse", "", "You said no on Linear's page. Nothing changed."],
    ["end", undefined, SAID.timedOut],
    ["fail", undefined, "Linear did not accept the sign-in. Start it again."],
    ["fail", "", "The sign-in did not work. Try again."],
  ] as const)("says that it did not work (%s, %s) and starts again on a press", async (how, reason, words) => {
    const { user, box } = await start();
    await press(user, await link());
    await act(async () => fake[how](reason));
    expect(await screen.findByRole("heading", { name: "Linear is not connected" })).toBeInTheDocument();
    expect(box).toHaveTextContent(words);
    expect(fake.asked("app_sign_in.start")).toHaveLength(1);
    await user.click(within(box).getByRole("button", { name: "Try again" }));
    expect(await link()).toHaveAttribute("href", fake.waiting.url);
    expect(fake.asked("app_sign_in.start")).toHaveLength(2);
  });

  it("says why it could not start, without what only a developer reads", async () => {
    let broken = true;
    const { user, box } = await start({
      "app_sign_in.start": (params) => {
        if (broken) throw new RpcFailure("internal", "Could not reach the server in time to send app_sign_in.start.");
        return fake.answer("app_sign_in.start", params);
      },
    });
    expect(await within(box).findByRole("alert")).toHaveTextContent("zerohead could not start the sign-in. Try again.");
    broken = false;
    await user.click(within(box).getByRole("button", { name: "Try again" }));
    expect(await link()).toBeInTheDocument();
  });

  it("says when this device cannot start one, and starts nothing", async () => {
    fake.unavailable = SAID.notHere;
    const { box } = await start();
    expect(await within(box).findByText(fake.unavailable)).toBeInTheDocument();
    expect(within(box).queryByRole("link")).toBeNull();
    expect(within(box).getByRole("button", { name: "Close" })).toBeInTheDocument();
    expect(fake.asked("app_sign_in.start")).toHaveLength(0);
  });

  it("sends the owner to the computer when the page only comes back there", async () => {
    fake.onlyOnComputer = true;
    place.onComputer = false;
    const { user, box } = await start();
    expect(await within(box).findByText(/a browser on the computer that runs zerohead/)).toBeInTheDocument();
    expect(within(box).queryByRole("link", { name: "Sign in to Linear" })).toBeNull();
    await user.click(within(box).getByRole("button", { name: "Close" }));
    place.onComputer = true;
    await user.click(main().getByRole("button", { name: "Linear" }));
    expect(await link()).toBeInTheDocument();
  });

  it("says that the connection is lost and goes on when it is back", async () => {
    const { user, box, sockets } = await start();
    await press(user, await link());
    await act(async () => sockets[0]!.triggerClose({ code: 1006 }));
    expect(await within(box).findByText(/The connection to your computer is lost/)).toBeInTheDocument();
    // It was finished in the other window meanwhile, and nobody could say so.
    fake.onEvent = () => {};
    fake.finish();
    await waitFor(() => expect(sockets.length).toBeGreaterThan(1), { timeout: 5000 });
    await act(async () => sockets.at(-1)!.triggerOpen());
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
    expect(fake.asked("app_sign_in.start")).toHaveLength(1);
  });

  it("asks again when the owner comes back to the window, without an event", async () => {
    const { user } = await start();
    await press(user, await link());
    fake.onEvent = () => {};
    fake.finish();
    await act(async () => void window.dispatchEvent(new Event("visibilitychange")));
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
  });

  it("goes on after a reload, also when it was finished meanwhile", async () => {
    const flow = (fake.answer("app_sign_in.start", { app_id: "linear" }) as { sign_in: { id: string } }).sign_in;
    fake.calls = [];
    sessionStorage.setItem("zerohead.app_sign_in", JSON.stringify({ key: "comp-1:linear", id: flow.id }));
    fake.finish();
    await open(fake, "/connectors?app=linear");
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
    expect(fake.asked("app_sign_in.start")).toHaveLength(0);
  });

  it("goes on with one that another window started, and leaves it alone", async () => {
    fake.answer("app_sign_in.start", { app_id: "linear" });
    fake.calls = [];
    const { user, box } = await start();
    expect(await link()).toHaveAttribute("href", fake.waiting.url);
    expect(box).toHaveTextContent("This was started before. You can go on with it here.");
    await user.click(within(box).getByRole("button", { name: "Cancel" }));
    await act(async () => void (await new Promise((done) => setTimeout(done, 20))));
    expect(fake.calls.filter((c) => /start|cancel/.test(c.method))).toHaveLength(0);
  });

  it("is connected when another device was faster", async () => {
    await start();
    await link();
    await act(async () => {
      fake.answer("app_sign_in.start", { app_id: "linear" });
      fake.finish();
    });
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
  });
});

describe("a sign-in the computer does not know any more", () => {
  it("is over after a restart, and starts again on a press", async () => {
    sessionStorage.setItem("zerohead.app_sign_in", JSON.stringify({ key: "comp-1:linear", id: "before-the-restart" }));
    const { user } = await open(fake, "/connectors?app=linear");
    const box = await dialog();
    await waitFor(() => expect(within(box).getByRole("status")).toHaveTextContent(SAID.gone));
    expect(fake.asked("app_sign_in.start")).toHaveLength(0);
    await user.click(within(box).getByRole("button", { name: "Try again" }));
    expect(await link()).toBeInTheDocument();
  });
});

describe("a connected app's page", () => {
  const clickup = (over: Partial<Connector> = {}) =>
    signedInConnector("c-1", "clickup", "ClickUp", {
      ...over,
      sign_in: { app_id: "clickup", account: "Acme <b>", needs_sign_in: false, signed_in_at: 1, calls_last_day: 42, free_calls_per_day: 100, ...over.sign_in },
    });

  it("says whose account, who and what in words, and the address only under Advanced", async () => {
    fake.connectors = [clickup()];
    await open(fake, "/connectors/c-1", {
      "connectors.test": () => ({
        ok: true, skipped: [], skipped_total: 0,
        tools: [{ name: "search", exposed_name: "x_clickup_search", description: "Finds things.", needs_approval: false, read_only: true }],
      }),
    });
    expect(await main().findByRole("heading", { level: 1, name: "ClickUp" })).toBeInTheDocument();
    expect(screen.getByTestId("app-state")).toHaveTextContent("Signed in as Acme <b>.");
    const page = screen.getByRole("main");
    expect(page).toHaveTextContent("Your bots used ClickUp 42 times in the last 24 hours. ClickUp's free plan allows 100.");
    expect(page).toHaveTextContent("ReadAllowed");
    expect(page).toHaveTextContent("Something new from ClickUpOff until you allow it");
    expect(await main().findByText(/^All your bots\./)).toBeInTheDocument();
    expect(read(page)).not.toContain("mcp.clickup.example");
    expect(read(page)).not.toMatch(TECHNICAL);
    expect(page.querySelector("details")).toHaveTextContent("https://mcp.clickup.example/mcp");
    // Looking at the page uses none of the app's daily calls.
    expect(main().queryByTestId("connector-tool")).toBeNull();
    await userEvent.click(main().getByRole("button", { name: "Show the list" }));
    expect(await main().findByTestId("connector-tool")).toHaveTextContent("search");
  });

  it("is removed after it says what that means", async () => {
    fake.connectors = [clickup()];
    const { user, calls, router } = await open(fake, "/connectors/c-1", {
      "connectors.delete": () => {
        fake.connectors = [];
        return {};
      },
    });
    await user.click(await main().findByRole("button", { name: "Remove" }));
    const box = await dialog();
    expect(box).toHaveTextContent("Nothing in ClickUp is deleted");
    expect(read(box)).not.toMatch(TECHNICAL);
    expect(calls.some((c) => c.method === "connectors.delete")).toBe(false);
    await user.click(within(box).getByRole("button", { name: "Remove ClickUp" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/connectors"));
    expect(calls.filter((c) => c.method === "connectors.delete")).toHaveLength(1);
  });

  it("adds another account in place, and leads to it", async () => {
    fake.connectors = [clickup()];
    const { user, router } = await open(fake, "/connectors/c-1");
    await user.click(await main().findByRole("button", { name: "Add another account" }));
    const box = await dialog();
    expect(box).toHaveTextContent("ClickUp is connected already. This adds another account.");
    expect(router.state.location.pathname + router.state.location.search).toBe("/connectors/c-1?add=account");
    await press(user, await link("Sign in to ClickUp"));
    expect(fake.asked("app_sign_in.start").map((c) => c.params)).toEqual([{ company_id: "comp-1", app_id: "clickup" }]);
    await act(async () => void fake.finish());
    expect(await within(box).findByRole("heading", { name: "ClickUp is connected" })).toBeInTheDocument();
    await user.click(within(box).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(router.state.location.search).toBe("");
    expect(fake.connectors.map((c) => c.name)).toEqual(["ClickUp", "ClickUp 2"]);
    expect(main().getByText(/^Your other account:/)).toHaveTextContent("Your other account: ClickUp 2 (Acme)");
    await user.click(main().getByRole("link", { name: "ClickUp 2" }));
    expect(await main().findByRole("heading", { level: 1, name: "ClickUp 2" })).toBeInTheDocument();
  });

  it("goes on adding an account after a reload", async () => {
    fake.connectors = [clickup()];
    await open(fake, "/connectors/c-1?add=account");
    expect(await link("Sign in to ClickUp")).toBeInTheDocument();
  });

  it("is signed in to again from its page, with the same connector", async () => {
    fake.connectors = [clickup({ sign_in: { app_id: "clickup", needs_sign_in: true, signed_in_at: 1 } })];
    const { user } = await open(fake, "/connectors/c-1");
    expect(await main().findByText("Signed out of Acme <b>.")).toBeInTheDocument();
    await user.click(main().getByRole("button", { name: "Sign in to ClickUp again" }));
    const go = await link("Sign in to ClickUp");
    expect(fake.asked("app_sign_in.start")[0]!.params).toEqual({ company_id: "comp-1", connector_id: "c-1" });
    await press(user, go);
    await act(async () => void fake.finish());
    const box = await dialog();
    expect(await within(box).findByRole("heading", { name: "ClickUp is connected" })).toBeInTheDocument();
    expect(box).toHaveTextContent("Your bots can use it again, as before.");
    await user.click(within(box).getByRole("button", { name: "Done" }));
    expect(main().queryByRole("button", { name: "Sign in to ClickUp again" })).toBeNull();
    expect(main().getByRole("button", { name: "Sign in again" })).toBeInTheDocument();
  });
});

describe("SignInAgain, wherever it stands", () => {
  it("is one button with the same dialog, and nothing for a connector that is fine", async () => {
    fake.connectors = [signedInConnector("c-1", "linear", "Linear")];
    const { user, router } = await open(fake, "/");
    await waitFor(() => expect(fake.asked("connectors.list").length).toBeGreaterThan(0));
    expect(main().queryByRole("button", { name: /Sign in/ })).toBeNull();
    await act(async () => fake.signOut("c-1"));
    await user.click(await main().findByRole("button", { name: "Sign in to Linear again" }));
    await press(user, await link());
    await act(async () => void fake.finish());
    expect(await screen.findByRole("heading", { name: "Linear is connected" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(main().queryByRole("button", { name: /Sign in/ })).toBeNull();
    expect(router.state.location.pathname).toBe("/");
  });
});

describe("an app that goes through Composio", () => {
  const GMAIL: ComposioToolkit = {
    slug: "gmail", name: "Gmail", description: "Email.", auth_schemes: ["OAUTH2"], managed_auth_schemes: ["OAUTH2"], featured: true,
  };
  const gmail = (account_status: string, updated_at = 1): Connector =>
    ({ ...signedInConnector("g-1", "gmail", "Gmail"), kind: "composio", url: "", auth: { type: "none" }, sign_in: undefined, updated_at,
      composio: { toolkit: "gmail", version: "1", account_status, imported: false } }) as unknown as Connector;
  const cli = (over: Partial<ComposioCliStatus>): ComposioCliStatus => ({
    platform: "linux", offered: true, found: true, version_ok: true, needed_version: "0.6.6", phase: "signed_out", calls: "none",
    key: { set: false }, install: { output: [] }, ...over,
  });

  it("sets Composio up in place, and goes on with the app that was pressed", async () => {
    let state = cli({ phase: "missing", found: false, install: { output: [], command: "curl composio | sh" } });
    const confirmed: unknown[] = [];
    const { user, calls, emit } = await open(fake, "/connectors", {
      "composio.cli_status": () => state,
      "composio.cli_install": (p) => (confirmed.push(p.confirm), (state = cli({}))),
      "composio.cli_login": () => (state = cli({ phase: "waiting", login_url: "https://composio.example/login" })),
      "composio.toolkits": () => ({ toolkits: [GMAIL] }),
      "composio.connect": () => {
        fake.connectors = [gmail("pending")];
        return { connector: fake.connectors[0], redirect_url: "https://composio.example/gmail", status: "pending" };
      },
    });
    await user.click(await main().findByRole("button", { name: "Gmail" }));
    const box = await dialog();
    expect(box).toHaveTextContent("What your bots read and write in Gmail passes through it.");
    expect(read(box)).not.toMatch(TECHNICAL);
    await user.click(await within(box).findByRole("button", { name: "Install it" }));
    expect(confirmed).toEqual(["curl composio | sh"]);
    await user.click(await within(box).findByRole("button", { name: "Continue" }));
    expect(await within(box).findByRole("link", { name: "Sign in to Composio" })).toHaveAttribute("rel", "noopener noreferrer");
    // Signed in at Composio, which the screen learns by asking.
    state = cli({ phase: "signed_in", calls: "cli" });
    const next = () => within(box).getByRole("button", { name: "Continue" });
    await waitFor(() => expect(within(box).queryByRole("link", { name: "Sign in to Composio" })).toBeNull(), { timeout: 5000 });
    await waitFor(() => expect(next()).toBeEnabled());
    expect(calls.some((c) => c.method === "composio.connect")).toBe(false);
    await user.click(next());
    await press(user, await within(box).findByRole("link", { name: "Sign in to Gmail" }));
    expect(await within(box).findByText(/Go on in the window that opened/)).toBeInTheDocument();
    fake.connectors = [gmail("active", 2)];
    await emit("connector.updated", { connector: fake.connectors[0] });
    expect(await screen.findByRole("heading", { name: "Gmail is connected" })).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "composio.connect")).toHaveLength(1);
  });

  it("uses a connector that was never finished again instead of making a second one", async () => {
    fake.connectors = [gmail("failed")];
    const { user, calls } = await open(fake, "/connectors?app=composio:gmail", {
      "composio.cli_status": () => cli({ phase: "signed_in", calls: "cli" }),
      "composio.toolkits": () => ({ toolkits: [GMAIL] }),
      "composio.connect": () => ({ connector: gmail("pending"), redirect_url: "https://composio.example/gmail", status: "pending" }),
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() =>
      expect(calls.find((c) => c.method === "composio.connect")?.params).toEqual({
        company_id: "comp-1", toolkit: "gmail", name: "Gmail", connector_id: "g-1",
      }),
    );
  });

  it("is in one place too, whatever its state, and says what signing in again would do", async () => {
    fake.connectors = [gmail("active")];
    const { router } = await open(fake, "/connectors", {
      "composio.cli_status": () => cli({ phase: "signed_in", calls: "cli" }),
      "composio.toolkits": () => ({ toolkits: [GMAIL] }),
    });
    expect(within(await main().findByRole("list", { name: "Connected apps" })).getByRole("link", { name: "Gmail" })).toBeInTheDocument();
    expect(within(main().getByRole("list", { name: "Apps to connect" })).queryByLabelText("Gmail")).toBeNull();
    // By its address it can still be opened. The computer keeps one connection of its own for it.
    await act(async () => void (await router.navigate("/connectors?app=composio:gmail")));
    const box = await dialog();
    expect(box).toHaveTextContent("The account you sign in to now takes the place of the one it has.");
    expect(box).not.toHaveTextContent("another account");
  });

  it("does not hide that an app it brings can be connected without it", async () => {
    fake.connectors = [{ ...gmail("active"), name: "Linear", composio: { ...gmail("active").composio!, toolkit: "linear" } }];
    const { user } = await open(fake);
    const row = within(await main().findByRole("list", { name: "Apps to connect" })).getByRole("button", { name: "Linear" }).closest("li")!;
    expect(row).toHaveTextContent("You have it through Composio. This connects it without Composio.");
    await user.click(screen.getByText("Advanced"));
    expect(main().queryByRole("button", { name: "Linear through Composio" })).toBeNull();
    expect(main().getByRole("button", { name: "Notion through Composio" })).toBeInTheDocument();
  });

  it("goes to Settings and back to the app where Composio cannot be signed in to", async () => {
    const { user, router } = await open(fake, "/connectors", {
      "composio.cli_status": () => cli({ offered: false, platform: "windows", phase: "unsupported" }),
    });
    await user.click(await main().findByRole("button", { name: "Slack" }));
    await user.click(await screen.findByRole("link", { name: "Set up Composio" }));
    expect(router.state.location.pathname).toBe("/settings/tools");
    await user.click(await screen.findByRole("link", { name: "Back to Slack" }));
    expect(router.state.location.search).toBe("?app=composio:slack");
    expect(await screen.findByRole("heading", { name: "Connect Slack" })).toBeInTheDocument();
  });

  it("leaves an app that only takes a key under Advanced", async () => {
    const keyed: ComposioToolkit = { ...GMAIL, slug: "tavily", name: "Tavily", auth_schemes: ["API_KEY"], managed_auth_schemes: [], featured: false };
    const { user } = await open(fake, "/connectors", {
      "composio.status": () => ({ key: { set: true } }),
      "composio.toolkits": (p) => ({ toolkits: p.search ? [keyed] : [GMAIL] }),
    });
    await user.type(await screen.findByRole("searchbox", { name: "Search apps" }), "tavily");
    expect(await main().findByText("What matches “tavily” is under Advanced.")).toBeInTheDocument();
    const more = main().getByRole("list", { name: "Other ways to connect" });
    expect(more.closest("details")).toHaveAttribute("open");
    await user.click(within(more).getByRole("button", { name: "Tavily" }));
    expect(await screen.findByLabelText("Tavily API key")).toHaveAttribute("type", "password");
  });
});
