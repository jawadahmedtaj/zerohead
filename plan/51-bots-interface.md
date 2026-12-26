# 51. Bots: a second, chat-first interface

Status: **approved by the owner on 2026-12-24 (§11), with the clickable mockups `plan/51-mockups/bots.html` and `dialogs.html`.** The build starts with packages P0 and D (appendix F). Written against 0.30.0, API level 70, company migration 0042, instance migration 0027. A first draft, and later the threads, were reviewed against the code, for safety and for ease of use, and changed after it.

It replaces two rules of `plan/31` ("only independent agents can chat", "assistants cannot message each other"). It also adds three ways for a run to start: work a bot starts from a chat (§4), a result that returns to a chat (§5), and a summary of old messages (§7). `AGENTS.md` "Spending safety" and `PRODUCT.md` line 24 must change in the same pull request that builds them.

## 1. What the owner asked for

1. An interface like Grok Bot, openbot.run or ChatGPT dots: a list of bots and one endless chat with each.
2. Possibly two interfaces for the same app.
3. Bots that hand work to other bots.
4. Files for each bot, such as `soul.md` and `memory.md`, and company-wide memory as it is set up now.

## 2. The short answer

- **Every agent becomes a bot by itself.** There is no second kind of agent and nothing to convert. One agent, two ways to work with it: talk to it, or give it tasks (§2.1). Budgets, approvals, teams and tools stay the same.
- **Two views of one company.** **Workspace** is today's app, **Chats** is new. Switching changes the view, never the data.
- **One kind of chat.** Today's Chat without a bot is removed once a bot's chat can do everything it can (§4.1). Old chats stay readable.
- **One main chat per bot, and threads under it.** A thread starts from a short summary of the main chat. Nothing from it returns unless the owner brings it over (§4.2).
- **The main chat is permanent.** Long work leaves the chat as a task and comes back as one result.
- **The chat looks endless, the runs stay short.** A bot sleeps between messages, so every spending rule still applies.
- **A hand-off is a task with a return address.**
- **Each bot has its own files.** Company memory stays as it is. The owner can read, edit and undo both.

### 2.1 One agent, two ways of working

| | **Talk** (Chats) | **Tasks** (Workspace) |
|---|---|---|
| Starts with | A message | A task, a routine, a trigger or another agent |
| Good for | Questions, quick changes, "do this and tell me" | Planned work with an owner, a status and a review |
| Ends with | A reply. The chat never closes | Done, or In review |
| Where it shows | The bot's chat | The task's page and the board |
| Time for one run | 10 minutes at most | As now, 30 minutes |

**The same in both:** name, `soul.md`, `memory.md`, skills, tools, connectors, team, budget, approvals and spending.

**How they meet**

- Long work asked for in a chat becomes a task, so it is on the board too, with a thread to talk about it (§4.2).
- A task given in Workspace stays there. It shows in the bot's side panel, and the bot knows about it when asked. It writes in the chat only when it needs the owner, so the chat does not turn into a work log.
- An agent's page has **Talk to Ada**. A bot's panel has **Open in Workspace**.

**What happens to agents that exist already.** Each one is in the Chats list after the update, with an empty chat. Nothing runs and nothing is spent until the owner writes. A new agent made in either view is in both. It introduces itself once, in its chat instead of in a task, so that is still one run.

**The exception.** An agent that is the owner's own script or web service takes tasks but does not hold a conversation. It stays in Workspace only, and bots can still hand it work. A paused bot keeps messages until it is resumed. An archived one can be read and not written to.

**Words.** Chats says "bot". Workspace, Settings, notifications and the code keep "agent".

## 3. The Chats view

### On a computer

```
┌──────────────────┬───────────────────────────────┬────────────────┐
│ Chats |Workspace │ Ada · Lead · Working        ⋯ │ In progress    │
│ Search      + ⋯  │            Today              │  Check prices  │
│ Needs you      1 │        ┌────────────────────┐ │ Results        │
│                  │        │Are our prices right?│ │  Launch plan   │
│ (A) Ada     9:41 │        └────────────────────┘ │ Threads        │
│  Bo is checking… │ ┌───────────────────────────┐ │  Launch email  │
│   :.. Printer    │ │I'll ask Bo to check them. │ │ Ada's files    │
│   :.. Email Done │ └───────────────────────────┘ │  soul.md       │
│ (B) Bo    2 9:40 │  ▸ What Ada did · 12 s        │  memory.md     │
│  Wants to send … │  Ada asked Bo · Working       │ Company memory │
│ (C) Cy      Tue  │    Open · Stop                │ Spending       │
│                  │ [ Message Ada              ↑] │                │
└──────────────────┴───────────────────────────────┴────────────────┘
```

- **Left:** the switch, search, **+**, **Needs you**, then the bots, newest first with pinned ones on top. A row has the face, name, last line, time and unread count. Its threads hang under it on dotted lines (§4.2). A menu (⋯) beside **+** has Company memory, Old chats, Routines, Spending, Settings and the other companies. Nothing is docked at the bottom.
- **Middle:** the chat. Both sides have message boxes with the card corner of `DESIGN.md` (8 px), day dividers and a "New" line where unread starts. While a bot works, its line says what it is doing.
- **Right, can be closed:** the bot's work (**Needs you, In progress, Planned, Closed**), threads, results, files, routines, spending and settings.
- **Reading back never jumps.** A button says "3 new messages". Older messages load without moving the line being read.
- **Reply to one message** quotes it, so a follow-up is not mixed up with running work.

**Search** is the owner's. It covers bot names and every message in every main chat and thread, also archived ones ("Archived: Find a printer"), and opens the chat at that message. The bot's own `chat_search` covers only the conversation it is in. **Results** lists files, finished work and hand-offs, and messages the owner starred. Each links back to its place in the chat.

**Needs you is the whole Inbox**, not a filter on bots, so company-wide items (a spend fault, an expired account) are never hidden.

**+ makes a bot in one small sheet:** name, what it does, which tool and model. Then its chat opens. The full steps stay in Workspace.

**Changing a bot by talking to it.** If the owner says "always do this", a bot that may not change its own rules shows the change as a card: **Use it** or **Ignore**.

### On a phone

The list first, then one chat full screen with a back arrow. **There is no bottom bar.** **Needs you** is a row above the bots, and the same ⋯ menu as on a computer is beside **+**. A bot's files are in its own panel. A button in the chat's top row opens the right-hand panel as a full screen. The switch to Workspace is above the list.

### The first start

With no company yet, the first screen asks three things: the bot's name, what it should help with, and the company's name ("Personal" is filled in). **Start chatting** makes both and opens the chat. Nothing runs until the owner writes. Templates and import stay one click away. Settings and Skills open without a company, as now.

### Alerts

A push for: something needs the owner, or work started from a chat has finished, failed or stalled. No push for an ordinary quick reply while the chat is open. Each bot can be muted, except for what needs the owner.

### Rules it keeps

Only faces are round. No shadows. Water means running, amber only means the owner is needed, so an unread count is plain. The running line, the page tint and Alpine's pine rail stay. While an approval card is open it has the one main button, and Send becomes a plain one. Approve keeps its confirmation.

### Switching, and today's screens

The switch is also in Settings → General → Appearance and in Ctrl/Cmd+K, and is saved per device like the theme. Today's view stays the default. Every address works in both views, so notifications and links keep working. The sidebar heading "Workspace" in today's app gets another name, so the word means one thing.

| Today | Then |
|---|---|
| Assistants | Becomes Chats. The newest open thread of each becomes its main chat, with its messages. Its other threads stay threads under the bot, and can still be written in |
| Chat (without a bot) | **Removed**, as the last step (§9). Its conversations stay readable under **Old chats**. **Continue with a bot** opens one as a new thread with that bot, starting from a short summary of it. Nothing runs until the owner writes. Old links open Old chats |
| Home, Tasks, Team, Inbox, Memory and the rest | Stay in Workspace |
| Telegram, Slack, WhatsApp | The owner can choose per connection that a message goes to a bot's chat. Existing ones keep making tasks until changed. **Titles only** still applies |

### Look and voice (the owner, 2026-12-26)

Initials and rings were too bland. Every agent is now a fuzzy character that acts out its state and what it does at this moment, and the owner can choose how each one looks and talks (`DESIGN.md`, "Agent faces"). The look is handed out when an agent is made. The voice is set only by the owner, stands in the prompt after the instructions, and grants nothing. The side panel shows what needs him, what goes on, threads and three results. Finished work, files, routines and settings are one line each until pressed, and he can drag its edge.

## 4. One chat per bot

**A bot can talk while it works.** It gets two lanes, with one run at a time in each:

- **Talking:** the owner's messages and returning results. 10 minutes at most. Threads each have their own (§4.2).
- **Working:** tasks, routines and hand-offs, as now. Threads the bot started work beside it (§4.2).

For anything long, the bot starts a thread (§4.2), or, inside a thread, calls `start_work {title, brief}`. Either makes a normal task for itself, shown in the chat with **Open** and **Stop**. If a reply runs long because the bot did not do that, the owner can stop it, or a message says it reached 10 minutes and offers **Continue as work**.

- **One extra run slot for the whole install** is kept for the owner's messages, so two long tasks cannot lock the owner out.
- The owner's own messages have a separate limit, 60 an hour per bot, which can be changed. Everything a bot causes counts toward today's limit of 12.
- Budgets, holds and usage windows stop both lanes, as now. The message is kept, and the chat says why there is no answer and what to press.
- Messages sent close together get one answer. A message sent during a reply waits for it. Changing the direction of a running reply comes later.
- Only one lane at a time can use the managed browser.

### 4.1 Everything today's Chat can do, for every bot

The old Chat is removed only when all of this works in a bot's chat, on the web, on a phone and in the terminal app.

| | In a bot's chat |
|---|---|
| Tool, model and thinking level | Chosen in the chat's top row, for this chat only. Tasks keep the bot's own settings |
| Pictures, video, audio | Add, paste or drop, also without any text |
| Voice, `/` commands, skills | The same. `/compact` shortens what the bot has to remember, `/new` starts fresh |
| Live reply | Text appears as the tool sends it. The owner can keep writing meanwhile |
| **Stop** | Keeps the text so far, and can also take back a waiting message |
| **Retry** | On a failed or stopped reply |
| Older messages, reading mode on a phone | The same, without jumping |
| Long messages | Up to 64,000 characters. Never cut without saying so. If a tool cannot take it, the chat says so before sending |
| Cost | Tool, model and cost of each reply. Never $0 when the price is unknown |
| Cards, attachments, use from another computer | The same |
| Cleaning up | **Start fresh** (§7), or delete the messages after a confirmation |

New for both: **Reply** to one message, **Turn into a task**, **Star**.

**Answer only.** A switch in every chat. While it is on, the bot replies but cannot change anything, use the owner's apps, start work or ask other bots. It can read its memory and the files in the message. This replaces the old Chat's safety, where the model had no tools of the company.

**What goes away with the old Chat**

- Chatting with no company at all. The first start makes one in a few seconds.
- Replies outside any budget. They now count in Spending, so the numbers there go up, and a full budget stops them with a line that says so.

### 4.2 Threads

Built the way OpenMausBot does it, with rules of the owner's on top: a thread **starts from a short text**, **nothing said in it goes back without his approval**, and **the main chat can start, watch and control the bot's threads**.

**What it is.** Another conversation with the same bot, for one subject. It has the same `soul.md`, `memory.md`, skills, tools and budget. It has its own messages, unread count, model, Stop, approvals, results and notes.

**When the owner starts one**

- **New thread** in the chat's top row, in the bot's panel, or `/thread`. **Start a thread here** on a message starts from that point.
- It opens at once and empty, and says that it will start with a short summary of the main chat, and up to when. That point is fixed when the thread is opened, so nothing said later gets in, also when the first message comes much later. An unsent draft keeps the thread in the list as **Not sent**. **Start without it** turns that off. Nothing runs until the owner writes.
- With his first message, one short run without tools writes the summary. It is billed and counted like any other. A main chat that already has a recent summary (§7) uses that one instead.
- The summary is a folded card at the top: "Starts from Ada's chat, up to 9:41 · 3 points". The owner can open it, change it and go to the main chat. A change counts from his next message, and the card says so. A thread cannot look things up in the main chat, so what he takes out stays out. The messages themselves are never copied into the thread.
- If the summary fails, the card says so and offers **Try again** and **Write it myself**. Until then the bot gets the newest messages of the main chat up to the fixed point.
- What is said in the main chat afterwards does not reach the thread.

**When the bot starts one.** In its main chat the bot can start threads itself, when the owner asks for several things or for something long: `start_thread {title, brief, project?, model?}`.

- It writes the brief, and the brief is all the thread starts with. No summary run is needed. The card at the top says "Ada started this thread" and opens the brief.
- Long work runs as a normal task, up to 30 minutes, in a project if one is named. The task is on the board, and the thread is where the owner can talk about it. The thread's top card names it ("Task 43"), and the bot's side panel lists it once, under Threads. So `start_thread` is what the bot uses in the main chat, and `start_work` is what it uses inside a thread.
- The main chat shows one live card with every thread it started: state, what it is doing, **Stop**, **Open**, **Retry** when it failed, and **Bring over** when it is done. A thread the owner started has the same card, with one row, at the place where he started it. Until something was brought over it says "Done. Nothing brought over yet."
- At most three in one reply. A thread cannot start threads.

**Watching and controlling.** The bot has these in its main chat, for all its threads, also those the owner started:

| Tool | What it does |
|---|---|
| `thread_list` | A reference, state, step and what it waits for as fixed words, time and cost. **Never what is said in it** |
| `thread_send` | Writes to a thread. It appears there as "From Ada's main chat" |
| `thread_stop`, `thread_archive`, `thread_restore`, `thread_rename` | As the owner can. Each leaves a line in both chats |

- "What are the threads doing?", "Stop the printer thread" and "Archive the finished ones" therefore work by talking.
- **Names.** A thread names itself after its first message, so its name can give away what it is about. The bot gets such a name only as "Thread 4". The app puts the real name on the owner's screen, and when he writes a thread's name in the main chat, the app tells the bot which thread he means. Names the bot gave itself it knows.
- **What it cannot know, it says.** Asked what a thread decided, the bot answers that it sees the thread and its state, does not read it, and that he can open it or bring the answer over.
- The bot cannot delete a thread, answer a question or approval that is for the owner, or change what a thread may do.
- Watching costs nothing: the app updates the card. When a thread fails, stalls or needs the owner, the app says so in the main chat, with **Open**, and with a push. The bot is not shown that line's text. No run is made for that, and the bot does not look by itself on a timer.

**What stays in it.** While talking in a thread, the bot saves what it learns in **Notes of this thread**, a page that only this thread reads. It cannot write to `soul.md`, `memory.md` or company memory from there. If it wants to, or the owner says "always do this", the change is a card he accepts or ignores.

**Bringing something over**

1. The owner presses **Bring over**, in the thread or on one of its messages. The bot may also suggest a line, as a card.
2. He sees the exact text and can change it. A tick box adds it to `memory.md` as well.
3. The main chat gets that text as one entry, with the thread's name and **Open**.
   - From a thread the owner started: nothing runs. The bot reads it with his next message.
   - From a thread the bot started: the bot was waiting for it, so it answers once. **Dismiss** ends the waiting without an answer. Threads started together do not wait for each other.
   - In the thread, a line says that it went over, with **Open the main chat**.
   - The box is filled with the last finished reply. A stopped or failed one is never filled in.
4. For threads the bot started, the owner can tick **Always do this**. Then the final answer of such a thread comes over by itself, and only that, never the talk. Several that end close together give one answer. It is per bot. While it is on, each such thread says "The final answer goes to the main chat by itself" with **Turn off**, and the bot's ⋯ menu has the same. An answer over 2,000 characters waits for him to shorten it, and a failed or partial one never goes over.

Nothing else crosses. The main chat's searches, summaries and memory pages leave out what is said in threads.

**In the list.** Pressing a bot opens its main chat. Up to three threads are shown under it. **One dotted main line** runs from the bot's face down to its last thread, and a short dotted branch goes off to each. The main line moves in water while any of the threads works, and is grey and still otherwise. Each branch has its own thread's colour:

| Branch | Word beside it | Meaning |
|---|---|---|
| Water, dots moving toward the thread | Working | It is running |
| Yellow, still | Needs you | It waits for the owner: a question, an approval, a change to accept, a budget that is used up, or the limit of 12 runs |
| Yellow, still | Failed | It failed and has **Retry** |
| Green, still | Done | It finished. "Done, new" until the owner has opened it |
| Grey, still | Stopped, Waiting or Not sent | It was stopped, it waits for room to run or for a usage window, or it holds a draft |

- Order: needs you and failed, working, waiting, stopped, done, and the newest first in each.
- **A toggle only from the fourth thread on:** "2 more", which opens and closes the rest. Closed, it still says how many of them need the owner and how many work, and the main line moves if any of them does. The thread being read stays in the list when the rest is closed.
- **Tight rows:** 22 px on a computer and 28 px on a phone. The owner asked for it. On a phone that is below the app's own 44 px for touch. On a computer it is just below the 24 px of WCAG 2.2 AA, which allows it when the same action has a bigger target on the page: the bot's panel lists the threads in rows of 28 px, and of 44 px on a phone. `PRODUCT.md` gets this one exception.
- For a screen reader each row says what it is: "Party for the launch, thread with Ada, Needs you". Opening and closing the toggle keeps the focus on it.
- The word is always there, so the state is not told by colour or motion alone. With reduced motion the dots stand still.
- Yellow is the same colour as everywhere else in the app for what needs the owner. **Green is new.** `DESIGN.md` says today that successes are plain text, so it changes with this: green is only for a finished thread. The colours are in the mockup. They must pass 4.5 to 1 for text and 3 to 1 for lines on every surface, also on the current row, and `pnpm --dir design check` gets them.

**Archiving.** In the thread's own ⋯ menu: **Archive thread**. It leaves the list. While it is running, or has an open question or approval, the app asks first. Stopping comes first and covers everything the thread started, so nothing keeps working out of sight. What was written is kept, and an open question or approval is closed as not answered, which wakes nobody. **Archived threads** is in the ⋯ menu of the bot's main chat and at the end of Threads in its panel, where a thread can be opened, restored, or deleted after a confirmation. Writing in an archived thread restores it. A restored thread comes back as Stopped or Done and starts nothing by itself. Deleting removes the talk and the notes. Tasks, files and costs stay. A thread names itself after its first message and can be renamed in the same menu.

**Several at once.** Up to three threads of one bot can work or answer at the same time, and its main chat can still answer beside them. The computer's own limit comes first: it is two runs at once unless the owner has raised it (Settings → General, up to 64), plus the one slot kept for his messages. A thread that has to wait for room says **Waiting** on a grey line. The thread and its card in the main chat say why, and that it starts by itself. If it is the computer's limit, there is a link to that setting. All conversations of a bot share its 60 messages an hour. Each thread works in its own folder. In a project it uses its own copy of the project where the project has copies switched on (`plan/34`), and otherwise two threads take turns in the same project. Each has its own browser tabs.

**When money or usage runs out.** A used-up budget turns the thread yellow with "Ada's monthly budget is used up. Your message is kept." and **Raise budget**. A full usage window is grey, with the time it resets. As today, a kept message is answered by itself once there is room again. A run that was cut short is not repeated without **Retry**.

**At the limit of 12 runs** the thread that hit it says so, with **Continue** in the thread and on its card in the main chat. It is one limit for the owner's message, so pressing it once is enough.

**What cannot be held back.** What a bot does in a thread is real: a task it makes is on the board, a file it changes in a project is changed, an email it sends is sent. Only the talk, its notes and its memory stay apart. A task a thread made is the owner's to see on the board. The bot's main chat gets only its state. A hand-off from a thread follows §5: the other bot gets the words that were sent, which the owner can read, and the result returns to the thread.

**Not in the first version:** threads inside threads, and OpenMausBot's side question (`/btw`), which answers once beside the chat and keeps nothing.

| | OpenMausBot | Here |
|---|---|---|
| Threads under a bot, each with its own model, Stop and notes | Yes | The same |
| Several at once | 3 or more | 3 |
| A new thread knows | The bot's memory only, or the bot's own brief. **Fork** copies the conversation up to a message | A short summary, which the owner sees and can change, or the bot's own brief |
| The bot starts threads | Yes, up to five in one turn | Yes, up to three in one reply |
| Result of a thread the bot started | Comes back by itself when the bot asked for it | After **Bring over**, or by itself once the owner chose **Always** |
| Back to the other chats | Passages from other chats are looked up by themselves, and the bot is told the last thing said in each | Only what the owner brings over |
| Thread notes to the bot's memory | The bot may save something "everywhere" by itself | Only through a card |

## 5. Bots handing work to bots

**One tool:** `ask_bot {bot, brief, done_when, reply: "result" | "advice" | "none", files?}`. It makes a normal task for the other bot.

In the first bot's chat the owner sees:

> **Ada asked Bo** to check the pricing page · Working, 4 min · Open · Stop
>
> **Bo finished:** three prices are out of date. · Open

**Open** shows exactly what was sent, the work and the result, and Back returns to the same place. A hand-off never becomes a row in the list of bots.

### How a result returns

1. It returns when the task is closed **and** its run has ended, or when the run failed or was stopped with nothing left to try.
2. **Waiting is not an end.** Waiting for the owner, held by a budget, or in review changes the line and nothing else.
3. Hand-offs made in the same run return together and start **one** reply.
4. Anything the other bot needs from the owner (an approval, a question, a browser takeover) shows in the first bot's chat and in Needs you. It is one request. Answering in either place settles it.
5. Stopped, archived, deleted or failed is always said in the chat. After 24 hours without an end, the owner is told once.
6. If the task is opened again later, a line says so and no bot is woken.

### Who may ask whom

| Setting | Meaning |
|---|---|
| **Off** | Bots do not ask each other |
| **Its team** (start value) | Bots below it and in its own team. For any other bot, the owner is asked: **Allow once**, **Always allow**, **No** |
| **Anyone in the company** | No question |

A bot that works on its own always starts with the question. **Always allow** covers one bot asking one other bot for work, in that direction. It never approves an outside action. Settings lists these pairs and can remove them. A bot with low trust is asked about every time, also inside its team, and has no **Always allow**, because its words can come from outside.

### Limits, kept in the engine

Every run knows what started it: a message from the owner, a routine, a trigger or a heartbeat. Everything that follows belongs to that same start, including subtasks, reports, comments, approvals, summaries and returning results.

| Limit | Start value |
|---|---|
| Runs from one message of the owner in Chats, counted from the first | 12, with one kept for the final answer |
| Bots deep, the first bot included | 3 |
| Hand-offs in one run | 4 |
| Threads started in one run | 3 |
| Asking a bot that is already in the chain, or sending the same open request again | Refused |
| Thanking, or replying to a result | Starts nothing |

Work given in Workspace, routines and triggers keep today's rules until a bot in them asks another bot or starts a thread. Then everything already counted counts.

At a limit the bot stops and the chat offers **Continue**, which allows 12 more. A run whose start is unknown does not begin. A count is used because it works even when a price is unknown; a dollar limit can be added. One switch, **Pause all hand-offs**, stops new ones and holds returning results.

### A hand-off gives no new power

The other bot works with its own tools, files and budget. An outside action through zerohead (a connected app, the managed browser, a tracker) in handed-off work, at any depth, always needs the owner's approval. The card says who asked, for which task, and exactly what will be sent. One bot's words are never the owner's approval, and results are quoted as another bot's words.

A bot that can run commands on the computer could still reach the outside by itself, as today. zerohead cannot stop that, so the app must not promise it. Handing work to the owner's own script or web service always asks first, because zerohead does not see what it does.

**Not in the first version:** rooms with several bots. They need their own rules for who speaks.

## 6. Files: each bot's own, and the company's

```
<company>/memory/                    company memory, exactly as now
<company>/agents/<agent id>/memory/  one per bot (today: only agents that work on their own)
    soul.md        who the bot is and its standing rules
    memory.md      what it must always remember, kept short
    threads/<id>.md  notes of one thread, read only there (§4.2)
    knowledge/ notes/ people/ decisions/ skills/    longer pages, read when needed
```

| File | Who writes it | When the bot sees it |
|---|---|---|
| `soul.md` | The owner. The bot only where today's "can change its own instructions" allows it | Every run, as instructions |
| `memory.md` | The bot and the owner | Every run, first 4,000 characters, quoted as notes and never as instructions |
| The bot's other pages | The bot and the owner | Named in the prompt, read when needed |
| Company memory | As now | As now |

- **`soul.md` is today's Instructions with a file behind it.** Runs use only the approved text. If the file is changed any other way, the owner sees the difference with **Use it** and **Put it back**, and until then nothing changes. For low-trust bots `memory.md` works the same way.
- **A bot in a team uses both memories.** Search covers both and labels each hit. Writing must say `mine` or `company`, so a private note never lands in the company by accident.
- **A bot on its own keeps to its own memory** until the owner lets it read the company's. `plan/14` promised that, so an update must not change it.
- **A bot's files and chat are never added to another bot's prompt.** A hand-off carries only what the bot chose to send. What a bot learns in a chat is kept in its own memory by default, including the owner's decisions there.
- **A manager keeps today's rights and gets no new ones.** Where the owner has turned on full control, it can read and change the `soul.md` of bots below it, as it can their instructions now. It never sees their `memory.md`, other pages or chat.
- **`memory.md` is for lasting facts**, not task status.
- Existing agents get `soul.md` from their instructions and an empty `memory.md`. Longer existing instructions are never cut.

**What this does not protect.** Bots on one computer run as the same user, so one that can run commands could open another's folder. Today's sandbox covers project work and not chats. The app must say this where private files are shown. Undo restores a page, but cannot take back what another bot has already read.

## 7. Keeping an endless chat inside a model's memory

Every message stays on screen. Each run is given the approved `soul.md`, `memory.md`, open work and hand-offs, a summary of older messages, the newest messages (24 or 24,000 characters, as the old Chat), and the new message or result in full. Pages from memory are chosen by what the owner just wrote.

- When about 12,000 characters have left that window, one short summary run without tools is made. It is billed, counted and shown as "Older messages summarised", which opens the summary. A failed attempt is not repeated for the same messages.
- `chat_search` lets a bot look up older messages in the conversation it is in, and in no other.
- **Start fresh** in the chat's menu makes the bot forget the chat. The messages stay on screen above a line. Its files stay.
- Sessions of the tools are not resumed at first, so a chat works the same on every tool and survives a change of model. Resuming can come later to save cost.

## 8. What is in the way today

Confirmed in the code.

1. Bots that chat cannot delegate, and bots that delegate cannot chat.
2. A delegated result never returns to a chat.
3. A busy bot cannot answer: one run per agent, oldest first, up to 30 minutes.
4. A chat is remembered for 20 messages or 16,000 characters. Older ones are dropped.
5. An agent uses its own memory or the company's, never both.
6. `soul.md` and `memory.md` are not allowed file names in memory.
7. Chats use up the 12 runs an hour, and two running tasks fill both default slots.
8. Agent chats have no paging and are pieced together from two lists.
9. No unread marks, and no push for a finished reply.
10. Claude Code, Codex and Cursor replies arrive in blocks, not word by word.
11. Two chat screens exist already, so a third would confuse.
12. In today's agent chats, a message over 16,000 characters loses its end without a word.
13. Memory is searched with the chat's title and not with the message, so one endless chat would always get the same pages.
14. Stopping a reply usually loses its text.
15. A message waits up to 2 seconds before anything starts.

**What helps:** the layout is chosen in one place, "What happened", approvals, cards, uploads, voice and the model picker can be reused, and stop, checkout and time limits already work per run.

## 9. Order of work

Each step can ship alone, behind an API level. How agents share the work is in appendix F and `plan/51-build-plan.md`.

| Step | What | Done when |
|---|---|---|
| 0 | Clickable mockup (`plan/51-mockups/bots.html`) | Approved 2026-12-24 |
| 1 | **Safety base:** what started each run, one limit over all of it | A test with bots told to keep waking each other stops at the limit, also after a restart |
| 2 | **Bot files** (§6), usable in today's app | A team bot reads both memories in one run. A shell edit of `soul.md` changes no run |
| 3 | **One chat per bot, and threads** (§4, §4.2, §7): lanes, `start_work` and its result, paging, unread, search, summary | A bot with a 20-minute task answers while it works. A fact from 300 messages ago is found. A word said only in a thread is in no prompt of the main chat until it is brought over |
| 4 | **Chats view** (§3) on web and phone. Assistants is retired at the end of this step | The browser tests pass in both designs and themes, on a phone, and under the hosted policy |
| 5 | **Hand-offs** (§5) | Ada → Bo → Ada gives one reply. Restart, stop, archive, budget hold and approval in the middle all end in a line the owner can see |
| 6 | **The rest of today's Chat** (§4.1), and Chats in the terminal app | Every row of §4.1 has a test on web, phone and terminal |
| 7 | **Remove the old Chat.** First its screen and all writing, one release later the code behind it | Old chats open, and **Continue with a bot** works. The owner has said yes |
| 8 | Word-by-word replies where a tool supports it, chat bridges, docs | Each on its own |
| 9 | Decide whether Chats becomes the default | After the owner has used it |

Going back is switching the view. The messages and files of the old Chat and of Assistants are never deleted by an update. Step 7 needs no change to the database, so the previous version can still open them.

## 10. Risks

| Risk | Answer |
|---|---|
| A bot starting many threads that each cost money | Three in one reply, at most three at once, all inside the 12 runs of the owner's message, with cost and **Stop** on the card |
| Bots waking each other and spending the subscription | One limit over everything that follows from one start, and an off switch |
| A chat costs more than expected, because each reply sends context again | Cost per reply and per bot on screen. Measured in step 3 before anything is made default |
| Private notes reaching the company or another bot | Explicit writes, readable hand-offs, a plain warning about what is not protected |
| A bot rewriting its own rules after reading something hostile | Only approved text is used |
| Work forgotten because the chat is quiet | Every started job ends in a line and a push |
| Losing old conversations | They stay where they are, readable. Nothing is converted or deleted by itself |
| Something from a thread reaching the main chat by a side door | Every tool checks which conversation asks (appendix H), and `thread_list` gives fixed words. One test that puts a marked word in a thread and looks for it in every prompt of the main chat, its searches, summaries, memory and decision pages, and in what each of its tools answers, also for a manager |
| Two views drifting apart | One data layer and shared parts |

## 11. What the owner decided (2026-12-24)

1. **Two views**, with today's as the default.
2. **A bot may ask its own team freely.** For any other bot the owner is asked once.
3. **One message may start 12 runs** before the bot stops and asks to continue.
4. **A lead bot:** the owner can pin any bot as the lead. It is first in the list and is not a new kind of bot. The first bot of a company is the lead from the start (the owner, 2026-12-27).
5. **Every agent is a bot by itself**, with two ways of working (§2.1).
6. **The Chat without a bot is removed** once a bot's chat can do the same (§4.1).
7. **The build is shared by several agents**, after he has tried the mockup and said go.
8. **No Files tab, and no bottom bar on a phone.** Files are in each bot's panel. The rest is in the menu at the top.
9. **Threads under a bot**, following OpenMausBot. They start from a short summary and give nothing back without his approval (§4.2).
10. **One dotted main line with a branch to each thread.** A branch moves while its thread works, is green when done and yellow when it needs him. A toggle only when a bot has more than three. Archiving is in the thread's menu.
11. **The main chat can start, watch and control the bot's threads.** It sees their state and not their talk. Their results come over with his approval, once or always.
12. **Dialogs in the whole app become one ticket** (`plan/51-mockups/dialogs.html`): the ridge on top, the facts on dotted lines, a dotted tear line, and the decision on the stub. He asked to merge the ticket and the landscape from the first six (`dialogs-first-six.html`).
    - It follows the design. Classic uses its own stone paper, dark or light, with the warm grey ridge (`--ridge-filter`). Alpine uses pine paper with the ridge in colour. The owner decided this, and that every dialog of the app uses it.
    - The picture follows the stakes: tall for the first start, normal for the rest, and lower and without the sun when something is stopped or deleted (in Alpine also grey).
    - **Fields have no box.** Text stands on a dotted line. A choice is a line like the facts, with its arrow right after the word and the app's own list. The whole line opens it. Focus makes the line solid.
    - A long form scrolls between the picture and the stub, so the buttons stay in view.
    - Today 29 files share one box (`web/src/components/Sheet.tsx`), so it is one package of its own that needs nothing else from this plan.

## 12. What others do

Studied 2026-12-24 from their sites, docs, issues and, where public, behaviour described in source. No code was copied.

| Product | Chat | Bot to bot | Files and memory | Lesson |
|---|---|---|---|---|
| [Grok Bot](https://docs.x.ai/grok-bot/chat-and-collaboration) | One endless chat per bot, reply threads | Direct messages, groups of 2–6 | Memory per bot with no screen to see it, one shared computer | Closest in look. It has no switch to stop bots messaging |
| [openbot.run](https://github.com/openbot-hub/openbot) | One main chat per bot, side threads | Direct messages, channels, 8 automatic assignments per request in a channel | A folder per bot and a shared one | Closest in build. Noncommercial licence, so ideas only. [Needless wake-ups reported](https://github.com/openbot-hub/openbot/issues/38751) |
| [OpenMausBot](https://github.com/milind-soni/OpenMausBot) | A main thread and others per bot | "Sent to Bolt" opens the exchange, depth 4 | `SOUL.md`, `MEMORY.md`, [notes per thread](https://github.com/milind-soni/OpenMausBot/blob/v0.1.215/docs/memory.md), undo | [A user mistook bot threads for his own](https://github.com/milind-soni/OpenMausBot/issues/3321) |
| [Orca](https://www.onorca.dev/docs/bots) | A home chat per bot, beside projects in one window | Question, hand-off or status. Group limit of 6 [removed](https://github.com/stablyai/orca/pull/46517) | `SOUL.md`, `MEMORY.md`, topic files | Good side panel. [241 wake-ups in six hours](https://github.com/stablyai/orca/issues/56499), ["feels like a work log"](https://github.com/stablyai/orca/issues/47811), [bots and projects confuse](https://github.com/stablyai/orca/issues/52001) |
| [ChatGPT dots](https://learn.chatgpt.com/docs/dots/tasks-and-memory.md) | One bot, one chat, an activity list | Hands work to separate threads | [Single memories cannot be seen or edited](https://help.openai.com/en/articles/20001529-dots-privacy-security-and-safety-faqs) | [Approvals got stuck in side threads](https://metedata.substack.com/p/chatgpt-dot-review-your-chief-of) |
| [Claude Duet](https://support.claude.com/en/articles/17631495-get-started-with-claude-duet) | One bot, a main thread and channels | Hands work to tasks | Editable topics | [So quiet that a reviewer forgot her tasks](https://www.chatprd.ai/how-i-ai/claude-duet-review) |

"openmusebot" is ambiguous: [Open Muse Bot](https://github.com/ummydev/open-muse-bot) is a phone app for one bot, and OpenMausBot fits the request better.

---

## Appendix: for whoever builds it

### A. Where each problem is

| §8 | Code |
|---|---|
| 1 | `crates/store/src/company/assistants.rs` `ensure_active_independent_agent`, `validate_chat_invariant`; `crates/server/src/mcp.rs` `task_create` |
| 2 | `crates/store/src/company/tasks.rs`, closure wake-ups (`p.kind NOT IN ('chat', 'personal')`) |
| 3 | `crates/engine/src/scheduler.rs` and `crates/store/src/company/runs.rs` `has_active_run` |
| 4 | `crates/engine/src/prompt.rs` `CHAT_MAX_TURNS`, `CHAT_MAX_CHARS`; `resume_session: None` in `scheduler.rs` |
| 5, 6 | `crates/engine/src/memory.rs` `MemoryScope::for_agent`; `crates/memory/src/lib.rs` `validate_path` |
| 7 | `crates/core/src/instance.rs`; `scheduler.rs` `plan_company` |
| 8, 9 | `web/src/pages/AssistantsPage.tsx`; `crates/server/src/rpc.rs` `tasks.comments`; `crates/server/src/push.rs` (failed replies do push) |
| 10 | `crates/runner/src/claude_code.rs`, `codex_stream.rs`, `cursor_stream.rs` |

### B. Origin and limits (step 1)

- `wakeups` and `runs` get `origin` and `root_id`. A `roots` row holds the kind, the authorising message or occurrence, runs used and allowed. The count is taken in the transaction that admits the run.
- Every insert goes through `INSERT_WAKEUP`, including assignment, comment, `report_up` replies, approval, unblocked, children done, `agent_run_now`, fallback requeue and introductions. Owner instructions and each authorised occurrence of a routine, trigger or heartbeat make a root. An automation a bot creates or changes needs the owner's approval before it can make roots.
- A root made by the owner's message in Chats is bounded from its first run. Any other root becomes bounded when it contains `ask_bot`, `start_work`, `start_thread` or `thread_send`, with the runs it already used. Everything automatic inherits the root: threads, work, assignments, reports, approvals, summaries, retries and returns. The twelfth run may answer and start nothing.
- An automatic cause on a bounded root never moves to another root. Automatic inputs of the same bounded root can share one run. A held or exhausted root waits.
- `wakeups_one_pending` keeps one marker per agent and task. Owner messages take priority, and the run claims exact entries and their roots. Across bounded roots only owner messages merge, and the newest root is charged.
- Unbounded inputs for the same agent and task share one run when their chain, conversation, generation and purpose match. Each distinct root is charged once, and the run inherits the root with the most runs already used (oldest first on a tie). When a retry joins fresh input, the fresh input's attempt history wins.
- `runs` gets a purpose (`chat`, `work`, `summary`).

### C. Chat (step 3)

- Keep `TaskKind::Chat`. Add `bot_chats` (`task_id` primary key, `agent_id`, `main_task_id` empty for the main chat, `context_from_seq`, `context_text`, `context_source`, `title_source`, `archived_at`, `last_seq`, `last_read_seq`, `delivered_seq`, `summary`, `summary_through_seq`, `generation`) and `bot_chat_entries` (`chat_task_id`, `seq`, `kind`, references, `created_at`), written in the same transaction as what they point to. What the owner has read and what the model was given are separate numbers. A partial unique index keeps one main chat per agent.
- Threads use `bot_chats.main_task_id`, not `tasks.parent_task_id`, which chats may not have (`validate_chat_invariant`). `wakeups_one_pending` is already per agent and task, so each conversation has its own.
- At creation a row freezes where its start text comes from: source chat, generation and last entry. The summary, its retry and the fallback stop there.
- Three kinds of lane key per agent: one for talking in the main chat, one for ordinary work, and one per thread that its talk, its summary and its linked task share. At most three thread keys are taken at once. Queued and launching runs count as taken. The slot, the hourly counts, the root, the budget reservation and the holds are all checked again in the transaction that admits the run, and the reservation is made before `tick_lock` is released, so a slow launch cannot block the owner's slot. The hourly counts are per agent and not per lane. Work without a thread (tasks from Workspace, routines, hand-offs) stays one at a time per agent, as now. A thread runs in `agents/<id>/threads/<task id>/`.
- In a thread, `memory_write` goes to `threads/<task id>.md`. Writes to `soul.md` (also with `can_edit_own_instructions`), `memory.md`, other pages and company memory become a proposal shown as a card. Decision pages made there go to the thread's notes. `validate_path` allows `threads/` only in bot repositories, and lists, indexes, prompts, summaries, templates and manager tools leave it out.
- **Bring over** is `bot_chats.bring {task_id, text, to_memory, key, result_id?, expected_revision?}`, owner only, 2,000 characters. The model gets the text quoted, as notes and not as instructions. Without `result_id` it writes one entry of kind `brought` and makes no wake-up. With it, it settles the request of a thread the bot started: `held` becomes `released`, the entry is written and one reply is queued under the request's root, all in one transaction. By hand and by **Always** compete for the same row, so it happens once. `bot_chats.dismiss_result` settles it without a wake-up.
- Results of `start_work` and hand-offs return to the conversation that asked, never to the main chat of the same bot.
- `start_thread` makes the `bot_chats` row (`started_by_run_id`, `brief`), the first entry, and a linked work task with the same root, in one transaction. The thread's `context_text` is the brief. Its settled answer goes through the delivery of appendix D with a state `held` until the owner brings it over, or straight on with `bots.threads_return = 'always'`.
- `thread_*` tools work only from the main chat of the same agent and only on its own threads. They return fixed words, IDs, times and costs. The step is an enum such as `reading` or `writing`. It is never `latestStep`, which returns a whole message, a path or a command. `thread_send` has its own entry kind, written by the sending run. It makes one explicit wake-up of the same agent under the root of that run. It must not reuse `send_chat_message`, which writes as the owner and closes his open questions, nor an agent's comment on its own task, which wakes nobody. A thread's run has none of these tools.
- Lines about a thread's state in the main chat are of kind `note`, make no wake-up and are left out of the prompt. The prompt gets a list of names and states instead.
- The starting summary uses purpose `summary` and at most 2,000 characters, and is charged to the owner's first message. There is one job per thread, kept also when it failed or was cut short, and the first reply waits until it has ended.
- A chat row is made when first opened or written to, for every agent whose adapter is not `http` or `process`. No wake-up is made for existing agents. For new ones the introduction (`intro_task_id`, today a Work task for team agents) is made as the chat.
- Backfill the chosen thread's comments and replies as entries. All its threads get their entries, not only the chosen one, marked as already read and processed. An assistant with only archived threads gets an empty main chat. The right to write its first instructions stays with the introduction that is still open, whichever thread that is (`intro_task_id` is not moved), and a used one is never given again. Pending runs and approvals on older threads finish there. The assistant's other threads become threads with no starting summary. An older app's `assistants.create_thread` makes a thread. Quick Capture uses the main chat instead of the newest thread (`capture.rs`).
- Lanes: make per-lane `has_active_run`, `last_run_at` (or chatting postpones heartbeats), `count_runs_since`, `limited_until` and the slot check. A reservation hold must be visible in one lane while the other runs. The web's single `runningRun` and the per-company browser session assume one.
- The capture gate keeps the newest capture as source note for the whole thread (`action_policy.rs` `source_note_path`). In a permanent chat it must end with that capture's work.
- Sends carry an idempotency key. `wake_scheduler` exists, but a pass can wait on worktree or Docker setup.
- **Answer only** uses Standalone Chat's locked-down tool settings. The summary is a second, stricter policy: no tools at all, also no web search. A tool that cannot promise that makes no summary, and the card offers **Write it myself**. `mcp: None` alone leaves shell tools, and today the lock depends on the text `standalone-chat:` in the agent ID (`crates/runner/src/lib.rs`), so make it a field of `RunSpec` and also filter the tool list of that run's token in `mcp.rs`. Claude Code keeps web search in Answer only, so never call that "no tools". The summary is excluded from replies, never brings back low-trust replies, and a late one is dropped if `generation` has moved.
- OpenCode and Pi take the prompt as an argument, which Windows limits to about 32,000 characters. Reuse Standalone Chat's cap of 20,000 bytes for them.
- Today a low-trust agent's own earlier replies are left out of its next prompt (`build_chat_turns`), so in one endless chat it would forget what it said. Give it its own replies back, quoted, in its own chat only. No other bot, summary for others or company memory gets them.
- Low-trust bots in a company that requires a sandbox cannot chat, because a chat has no project (`budgets.rs` `sandbox_required_for_task`). The chat must say so.

### D. Hand-offs (step 5)

- `handoffs`: task, asking chat or task, asking run, root, depth, generation, state, result reference, delivered at. Keyed by hand-off and generation. The group is sealed when the asking run ends, and completeness is checked there and at each settlement.
- `task_set_status done` closes a task before `result_text` exists, and failed or orphaned runs close no task. So settle from run finish, `finalize_exhausted_wakeup`, orphan recovery, owner closure, reassignment, archive and delete. Completion, entry and wake-up commit together. An interrupted delivery is shown as failed and never replayed.
- A hand-off from a chat returns by delivery only. One from a work task uses `parent_task_id` and `ChildrenDone` only. Otherwise both wake.
- Stopping a hand-off stops its descendants and retires their pending requests. Hand-off provenance passes to descendants, so asking again cannot avoid the forced approval.
- An approval is bound to its conversation, task, generation, actor, destination and exact arguments, and is checked again when used.
- A pending wake-up only says that there is something to do. Each message, result and retry is its own row with its root, state and attempts, and a run claims exact rows. After a restart, unclaimed rows make their wake-up again, finished work that was not settled is settled, and a claimed reply that was cut short is shown as failed.

### E. Files (step 2)

- `agents.instructions` stays the approved text, with the hash of the last file zerohead wrote. Save the database first. If the file equals that hash, rewrite it silently, so a crash is not read as tampering. Otherwise ask. Compare content before each run and when Files opens.
- Never judge by author: outside edits are committed as "user" (`sync_external_locked` in `crates/memory/src/lib.rs`), and a commit may contain other pages, so **Put it back** writes the approved text instead of using Git undo.
- `memory.write`, `delete`, `undo`, `approve` and the bot's `memory_write` go through the instructions rules for `soul.md`.
- `validate_path` is global. Allow the two root names only in bot repositories, exact lower case, and report variants such as `SOUL.md`. Listing and indexing skip root files today.
- These assume one memory: skill lookup, slash commands, `memory_scope` in `rpc.rs`, prompts, and skill use keyed by path. Templates carry own memory only for independent agents. Export `soul.md` as `instructions.md`, and leave `memory.md` out by default.
- Owner saves of instructions have no length check today. Warn above 8,000 characters, never cut.
- Switching "works on its own" keeps the folder and the chat. Company access changes from the next run.

### F. Packages for several agents

The full plan, with contracts, tables, files and test commands, is `plan/51-build-plan.md`. Where it differs from this spec, this spec wins. In particular its packages P1 and P2 (a separate store for personal conversations) are replaced by G below.

One package is one worktree and one pull request. Packages on one line can run at the same time.

| Wave | Packages |
|---|---|
| 0 | P0 one place that wakes an agent, no change for the user · D the new dialogs in the whole app (§11, item 12), which nothing else waits for |
| 1 | R1 what started each run · F0 file rules · T0 locked-down runs · B0 one browser user at a time · U0 a filled test company to update |
| 2 | R2 limits and Continue · V0 shared chat parts from today's screens |
| 3 | F1 bot files · V1 list with thread lines, and panel |
| 4 | C0 chat tables · F2 files on screen |
| 5 | L two lanes · V2 messages, message box, search, results |
| 6 | C1 what the model gets, summary · status of two lanes on screen |
| 7 | C2 one chat per bot, switched on |
| 8 | J `start_work` and its result · V3 the Chats page |
| 9 | W the switch, phone, links · H0 approvals for handed-off work |
| 10 | H1 hand-offs · H2 their cards and settings |
| 11 | H3 hand-offs switched on |
| 12 | G1 the rest of §4.1 on the server · G2 on web and phone · G3 terminal app |
| 13 | X1 the old Chat's screen and writing · one release later X2 its code |

- `scheduler.rs`, `tasks.rs`, `runs.rs`, `mcp.rs`, `rpc.rs`, `ws.rs`, `connect.rs`, the generated TypeScript, `events.ts`, `hooks.ts` and `AGENTS.md` have one owner at a time, in the order R1, R2, F1, C0, L, C1, C2, J, H0, H1, H3, G1. This is why most waves have two packages and not ten.
- Threads need no package of their own. C0 makes the tables with them, L counts lanes per conversation, C1 keeps them out of the main chat's prompts, C2 switches them on, F0 and F1 add `threads/`, and V1 to V3 draw them. J adds `start_thread`, the `thread_*` tools and the held results, together with `start_work`.
- Migration numbers and API levels are given out in merge order (company 0043 to 0050, levels 71 to 78, with 74 for the memory graph). Generated types are made again after each merge and never edited by hand.
- Before wave 7 is merged, an update is tried on a copy of a real company with the network off.
- Routines, triggers and heartbeats that exist before the update keep running as they are.

### G. Removing the old Chat

- **Add for §4.1:** `adapter_override` beside the existing model and effort overrides (refused for chats today), `answer_only`, stop by bot with partial text kept, messages without text, memory query from the newest owner messages, 64,000 characters checked when sent, `clear`, and an old chat as the source of a new thread. Accept skills marked `chat` or `assistants`.
- **Move before deleting:** compaction, the locked settings, the 60 ms delta flusher and the byte-limited transcript in `crates/server/src/standalone_chat.rs`; `model_choices` in the terminal app; reading mode and message styles in `chat.css` and `assistants.css`.
- **Retarget:** `operator.promote` (to a bot, the lead first), Media, Quick Capture, Inbox and Home links, `Ctrl/Cmd+K`, `FirstCompanyPage`, the terminal's `H`. `/settings` and Skills without a company hang on the old Chat's check in `App.tsx`, so separate them first.
- **X1:** `/chat` and `/chat/:id` open Old chats. `list`, `get`, attachments and an owner-confirmed `delete` keep working. Writes answer in words, since apps from level 42 on still call them. No migration.
- **X2:** remove the turn runtime, deltas and terminal writer. Keep the four tables and `<data dir>/chats/`. The hosted app keeps the old screen for computers below the X1 level until those are no longer supported.
- `StandaloneChat.test.tsx` and the nine tests in `crates/server/tests/standalone_chat.rs` move to bot chats before their code goes.

### H. What keeps a thread apart (from the review of 2026-12-24)

These hold before C2 switches threads on. They are in the code of today's tools, so they belong to R1, R2, F1, C1 and C2, and not to H0.

- **Every task and run knows its conversation.** `origin_chat_id` and its generation are written when a thread makes a task or starts a run, pass on to everything below it, and do not change when the task gets another assignee or parent.
- **Every agent tool checks it**, besides the org tree: `task_get`, `task_list_*`, `run_get`, `run_log`, `run_list_recent`, activity, attachments, feedback, snapshots, blockers and parents, also by direct ID and for managers. Outside its conversation such a task shows number, state and assignee. The one exception is the bot that was handed the work. Today `task_get` returns all comments of a chat to the same bot and to its managers.
- **Reports and comments** (`report_up`, `task_comment` on a task of another conversation) and what is sent to a tracker carry text out of a thread. From a thread they are shown to the owner as a card with the exact text first.
- **Approvals.** Two threads that ask for the same call get two approvals. Today they are matched by agent and arguments only (`approvals.rs`), so the second thread would never hear the answer. Requests without a task (hiring, deleting) store the conversation too. A decision wakes only its own conversation and is written only in that thread's notes.
- **Notes of a thread** are reached by the run's own conversation and never by a path the bot gives. The general read, search, history, diff, proposal and template calls refuse `threads/`. A decision is added to the notes and never replaces them.
- **Stop, archive and delete** first end the thread's current epoch: pending causes, unanswered requests, unused approvals and results on their way are closed without waking anyone, also those of tasks it made. Then runs are cancelled. A late finish records its cost and nothing else. Archiving or deleting the agent does this before its tasks are unassigned.
- **Not taken over from the review:** that a run which reads a result may start nothing (the 12 runs already end a loop, and a bot must be able to go on with a result), that a hand-off from a thread always needs the owner (§5 decides that), and that kept messages need **Resume** after a budget is raised (they run by themselves today).
