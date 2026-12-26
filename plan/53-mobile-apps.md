# 53 — Mobile apps for Android and iPhone

> **Status (2026-12-27):** milestone 1 is built (`mobile/`). Nothing is in a store. The owner chose Kotlin Multiplatform with shared Compose screens. This replaces "Native mobile apps: deferred" in `plan/03`.

## 1. Decisions

| Question | Answer |
|---|---|
| Technology | Kotlin Multiplatform, and Compose Multiplatform for the screens of both. One code base. On an iPhone Compose draws the controls itself, so they are zerohead's and not Apple's. |
| How it reaches the computer | Only through zerohead Connect, as a device like the hosted web app. No protocol change: PROTOCOL.md already has clients that are not browsers. |
| Getting in | A pairing code from the computer first, because it needs no account. Or an account that is there already. |
| Making an account | Not in the app. Accounts are made on the computer. An app that makes accounts also has to delete them (App Store rule 5.1.1), and Connect has no way to do that yet. |
| The device key | Made in the phone's key hardware (Android Keystore, Secure Enclave), for key agreement only. It cannot be read out, also not by the app. The sign-in and the remembered computer keys are encrypted on the phone, and are in no backup. |
| Oldest systems | Android 12 (API 31, the first whose Keystore does key agreement) and iOS 17. |
| Oldest computer | API level 78. An older one is told to update. |
| Look | Classic, light and dark with the system. The colours are held to `design/tokens.css` by a test. |

## 2. What is built (milestone 1)

- **Getting in:** pairing by code, account sign-in, the list of computers, signing out and forgetting. Both remove the phone at the service.
- **The channel:** HPKE, framing, pacing, the pinned computer key, reconnecting with the same waits and words as the web app. A request that changes something is never sent twice.
- **Home:** what needs the owner and who is working.
- **Inbox:** reading, answering questions and decisions, Continue at a run limit.
- **Approvals:** outside actions, hiring, deletion, one bot asking another, and an agent's own requests. Approve appears only when everything it allows is on the screen. In work one bot asked another for, that is every word from `approvals.payload`. Tracker writes and automation changes are answered on the computer.
- **Chats:** bots and threads, reading, writing, Stop, Try again, older messages.
- **Tasks:** the list, one task with what was said, writing to it, Stop, Mark as done, New task.
- **Settings:** the computer, the company, signing out.

## 3. What was found while building

- The computer sends one event for what happened, not one for each thing that follows. A new approval is also in the Inbox, and only `approval.requested` says so. `data/Changes.kt` holds these connections and has to stay in step with `web/src/api/events.ts`.
- Compose 1.13 needs Android SDK 37.1 to compile. The app still targets 36.

## 4. What is next

| Milestone | Contents | Needs from the owner |
|---|---|---|
| 2. Notifications | Android and iPhone do not take the web's push. Connect has to deliver through Google (FCM) and Apple (APNs), and the computer has to encrypt for the app's own key, so that neither they nor Connect can read a notification. A protocol revision, a Connect migration and an API level. | A Firebase project, and an Apple Developer account with a push key |
| 3. The rest of a chat | Words while they are written, photos and files, dictation, new threads, the model, the cards agents show | |
| 4. Stores | Store pages, signing, the answers about encryption and privacy, `site/content/privacy.md`, a release workflow | A Google Play account, the Apple account, the upload key |
| 5. More screens | Routines, Team, Spending, Memory | |

Until milestone 2 the web app on the Home Screen has notifications and these apps do not.

## 5. Not checked

- The encryption has had no security review by a person, as everywhere in Connect (PROTOCOL.md §7.7).
- The apps ran in the Android emulator and, in CI, start in the iPhone simulator. No real phone was used.
