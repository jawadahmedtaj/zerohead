# 52. Sign in to your apps directly, Composio second

Status: requested by the owner on 2026-12-24. He confirmed the five apps of §2 on 2026-12-25. Built on 2026-12-25: the sign-in for Linear, Notion, Granola and ClickUp on the computer's and Connect's side, and one list of apps with Composio second (§3) in the web app (API level 76; how it works is in `crates/connectors/DESIGN.md` §14 and `connect/PROTOCOL.md` §14). It was tested against a stand-in, and no real sign-in was made. Not built: task sync over MCP (§4), Google Calendar, and the same screens in the terminal app.

## 1. What the owner asked for

1. A first set of five apps that zerohead connects to by itself, from the owner's computer.
2. Every other app goes through Composio, which becomes the second choice.
3. Linear and ClickUp are set up through their own MCP servers.
4. Later, meetings build on this.
5. **Most users will not be developers.** They do not know what an API key or a token is, so no main path may ask for one.

## 2. The first five

| App | What it gives | How the user connects |
|---|---|---|
| Linear | Tasks | Sign in |
| ClickUp | Tasks, docs, time | Sign in |
| Notion | Pages and notes | Sign in |
| Google Calendar | When meetings are, who is in them, free times | Sign in, once Google has approved zerohead (§4) |
| Granola | Notes of meetings, and transcripts on its paid plans | Sign in |

The first three and Granola let an app introduce itself, so zerohead needs no account with them. Checked on 2026-12-24 by reading each server's public sign-in information. No sign-in was tried.

**Next in line, all with the same plain sign-in:** Fireflies and Otter (meetings), Cal.com (bookings), Todoist, Canva, Airtable, monday, Atlassian, Stripe.

**Through Composio for now**

- **Slack:** its MCP server accepts only apps from Slack's own marketplace or a company's internal ones.
- **Gmail and Google Drive:** Google asks for more proof before an app may read mail or all files.
- **GitHub, HubSpot, Asana, Microsoft 365:** each needs an app registered by zerohead first.

## 3. How it feels

- One list of apps, with search. Pressing one opens a dialog that says what the bots will be able to do, and has one button, **Sign in to Linear**. The browser opens, the user agrees, and the app says "Linear is connected".
- The words API key, token, OAuth, MCP, webhook and server are not on this path. "Any other MCP server" stays, under **Advanced**.
- After connecting, a sensible start: bots may read, and ask before they change anything. One line says so and can be changed.
- When a sign-in ends, the app says "Sign in to Linear again" with one button, in Needs you.
- It works from a phone and through Connect too, where the browser is not on the computer that runs zerohead.
- Apps that go through Composio are in the same list and say so in one line, because their data passes through another company.
- Connections that exist already, including keys for Linear and ClickUp, keep working and are not converted by themselves.

## 4. What has to be solved

- **Sign-in:** OAuth 2.1 with PKCE, finding the server's sign-in from its metadata. zerohead's own address publishes who it is (a client ID document), with self-registration where a server does not take that. Tokens are sealed with `connector.key` like today's credentials, renewed before they end, and never reach an agent, a client or a log. Two runs that renew at once must not lose the new token.
- **The way back** from the browser: to the computer itself when the browser is on it, and through Connect otherwise, sealed to the computer.
- **Google Calendar** needs an app registered by the owner, marked as an AI agent, and Google's check of it before strangers can use it. Its server also asks its own questions before some changes (`/mcp/v1self` works without them). Until it is approved, Calendar goes through Composio.
- **ClickUp counts calls.** Its free plan allows 100 MCP calls in 24 hours for one person, the next plan 300. Today's task sync looks every two minutes, which is 720 looks a day, so it cannot simply move over. Sync through MCP looks seldom and when the user opens the board, says when it last looked, and keeps most of the allowance for the bots. A key set up today keeps its faster sync, under Advanced.
- **Task sync over MCP:** the tools and their answers can change without notice. An answer that cannot be read changes nothing and says so. Writes keep the approvals of `plan/50`.
- Which tools a server offers can differ by the user's plan, and new tools start as not allowed.

## 5. Towards meetings

Calendar says when and with whom. Granola, later Fireflies or Otter, says what was said. Together with `people/` and `notes/` in memory, a bot can prepare a meeting and turn its notes into tasks. That is a plan of its own.

## 6. Order

1. Sign-in for MCP servers, with Linear, Notion and Granola.
2. ClickUp, and task sync for Linear and ClickUp through it.
3. One list of apps, with Composio second.
4. Google Calendar, when Google has approved it.
5. Meetings, after a plan.
