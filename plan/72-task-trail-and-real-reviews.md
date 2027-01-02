# 72. The trail of a task, and reviews that are really for the owner

Status: approved by the owner on 2027-01-02, after seeing mockups.

## 1. Why

He got lost between tasks and chats, and tasks said that they needed his review when they did not. In his company agents put tasks in review 213 times. 161 of those were parts of another task, which the agent above checks, and in 174 he neither wrote nor closed anything. 412 of 678 tasks were parts, and the list showed each as a row of its own. A part in review also woke nobody, because only a part that is over wakes the agent above.

## 2. In review means that the owner has to act (API level 91, company migration `0063_review_ask.sql`)

* `task_set_status` and `task_update` take `owner_action`, required with `in_review`: one short sentence, kept as `Task.review_ask` until the task leaves review. It stands in the list, in the task, on the card in the chat and in the Inbox. Without it the call is refused and says why, and finished work is marked done after the run as always.
* An answer of the owner on the task takes it out of review, so the run that reads it can finish it.
* Work for another agent (a part of an open task that has an agent, or work one bot handed to another) never goes to the owner this way. In review on it means done, so the agent above goes on by `ChildrenDone`, as for every part. It adds no new way to wake anybody. While a part, a blocker or a question in it is open, it stays as it is.
* What only the owner can do inside a part goes through `flag_for_owner`, as before.
* The owner may still set any status himself. A run with a refused tool question still leaves its task in review (`NOT_ALLOWED_NOTE`).
* Parts that were in review before this stay so until somebody closes them. Nothing wakes for them.

`CompanyDb::hand_in` decides which of the three it is. Test: `in_review_needs_something_for_the_owner_and_a_ready_part_is_done` in `crates/server/tests/mcp.rs`.

## 3. The trail

At the top of a task stands how it came to be: the chat, routine or trigger it began with, then every task above it with its agent and state, and the task itself as the title. Each step opens what it names.

* On a phone and in a low window it is one line with the faces until it is pressed.
* A long trail shows the first step and the last two, with the rest behind "2 more".
* Under the title stand only the parts that go on or need the owner. The others are one line, "9 of 14 done".
* A task from before its chat was kept begins with the top task. So does one of a trigger without steps after 30 days, when its event is deleted.

## 4. The list by job

Tasks has one row for each whole, with its parts folded under it. When a part needs the owner, the row of the whole says so and names it.
