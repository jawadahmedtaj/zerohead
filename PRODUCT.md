# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

The first user is a solo technical founder who runs a small company of AI agents from their own computer. They check in from a desk and from a phone, often between other work, and want to know in seconds whether anything needs them.

zerohead is a general platform: an agent can hold any role (engineer, designer, researcher, support), so later users are anyone who wants agents to work as a team under their control.

**Most users are not developers** (the owner, 2026-12-24). They do not know what an API key, a token, a webhook or a terminal is. The main way to set anything up is a button and a sign-in in the browser. Anything that needs a key or a command is under Advanced, and never the only way when a sign-in exists.

## Product Purpose

zerohead is a control plane for a company of AI agents. Agents work as employees in an org tree. Each has a role, a manager and instructions. They pick up tasks, work in short runs that always end, write what they learn into a shared company memory, and stay inside the budgets and approvals the owner sets. The owner watches and steers from a web app.

Success means the owner hands real work to agents and trusts the result. They decide only what needs a decision, and they never lose money to a runaway agent.

## Positioning

- **It runs on the owner's computer.** One Rust server and a web app. Every company lives in its own SQLite file and git repository in the owner's data folder. Agents use the owner's own command-line tools and subscriptions.
- **It cannot run away with the owner's money.** Nothing retries by itself. A run whose budget cannot be checked does not start. Reports and notifications never wake an agent; only the owner's decision on an approval does, once, and an app event the owner set a trigger to turn into a task, one open task at a time and within the trigger's caps. A bot that asks another bot for work starts work too, only where the owner lets it, at most three bots deep and within the twelve runs of the message or task it began with. Usage with an unknown price is never counted as free.
- **Company memory is alive.** Markdown pages in git that agents read and write through tools. Every change is a commit the owner can undo, and changes by agents the owner trusts less wait for approval.

## Operating Context

- The owner works on a desktop browser at the computer that runs the server, and from a phone, on the same network, through zerohead Connect from anywhere, or through the optional Chat bridge (Telegram, Slack, or WhatsApp).
- Agents are driven through their own command-line tools (Claude Code, Codex, OpenCode, Cursor, Pi) or as a script or an HTTP service. Each run spends the owner's subscription or API budget.
- What reaches the owner: approvals (a risky step, an outside tool call), memory proposals waiting for review, agents held by a budget, failed runs, and a company stopped because spend could not be recorded or its budget is used up. A full usage window pauses agents until it resets; the owner is told, but there is nothing to decide.

## Capabilities and Constraints

- Built: the server, seven agent adapters, company memory, budgets and usage windows, approvals, Web Push, connectors to outside MCP servers, and zerohead Connect (hosted at `connect.zerohead.app`). `plan/06-build-log.md` lists what is verified and what is not.
- Users install, never build: on Linux x86_64 one command (`curl -fsSL https://zerohead.app/install.sh | sh`) installs a single static program for the user, runs it as a `systemd --user` service and prints a pairing link. Releases are published since 0.1.0 (2026-12-01). macOS and Windows come later. Building from source is for contributors only.
- The hosted build of the app runs under a strict Content-Security-Policy: no inline script or style, nothing from another address, no `data:` images. Fonts, icons and images ship as files from the same address.
- In work one bot asked another for, every action outside through zerohead waits for the owner. A bot that can run commands on the computer can still reach the outside by itself, so never promise more.
- Secrets never reach a client: an agent's `env` and `headers` values show as "set".
- Terminology: company, agent, task, run, company memory (pages), approval, budget, usage window, connector, the owner, chat, thread.
- Every agent that can talk has one main chat that never ends, and threads beside it for one subject each. The owner always sees all of it. The agent is given the newest messages and a summary of the older ones. **Start fresh** makes it forget the talk and keeps the messages and its memory. What is said in a thread stays there until the owner brings it over. A bot can start threads and work of its own from its chat. The chat shows what each does and costs, with **Stop**. The result of a thread waits for the owner, who can also let final answers come over by themselves.
- The app and website each offer Classic (the default) and Alpine. Both designs support light and dark. The app keeps appearance controls in Settings and the website keeps them in the top bar. Undecided: paid tiers. The owner sets up the website's domain and Cloudflare account.

## Brand Commitments

- The name is **zerohead**, always lower case.
- Voice: plain sentences, short words, the product's own terms. States are said in words ("Waiting on you", "Held, budget used up"), never as codes. Raw data (logs, JSON, event names) is one click away and never on a main screen.
- No hype, no claims that are not verified. Unfinished things are labelled as unfinished.
- The look is set in `DESIGN.md`: muted and dark, an app with a sidebar, where only what needs the owner stands out.
- The reference system zerohead was designed after is never named, anywhere in the product or the repository.
- License: MIT.

## Evidence on Hand

- Real screens: mockups in `plan/07-mockups/` and screenshots of the current app.
- There are no users, testimonials, customer logos, usage numbers or press. Never invent any.

## Product Principles

1. **Only what needs the owner stands out.** Everything else is calm and can wait.
2. **Safety over convenience.** When something cannot be checked, nothing runs.
3. **Show states, not settings.** Say what each agent is doing now, in a sentence.
4. **The owner's computer, the owner's data.** Nothing leaves it unless the owner turns it on. The one exception the owner approved (2026-12-07) is the daily update check: a plain request for the release file (and a second for its signed statement when a newer version is listed), which sends nothing about the owner, the computer or its companies, and can be turned off (`zerohead update --mode off`, or Settings → Updates). When the owner opts in to the Chat bridge (Telegram, Slack, or WhatsApp), company names, agent names, Inbox titles, and (unless **Titles only** is on) short snippets leave the computer through those third-party chat servers without end-to-end encryption.
5. **Plain words first, raw data one click away.**

## Accessibility & Inclusion

WCAG 2.2 AA: text contrast at least 4.5:1 against what it actually sits on, full keyboard use with visible focus, state never carried by colour alone (always a word too), touch targets of at least 44 px on a phone, and every animation off under `prefers-reduced-motion`.

One exception, asked for by the owner (2026-12-24): the thread rows under a bot in Chats are 22 px on a computer and 28 px on a phone. WCAG 2.2 AA allows less than 24 px when the same action has a bigger target on the page: the bot's panel lists the same threads in rows of 28 px, and of 44 px on a phone.
