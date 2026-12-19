---
name: Voice note triage
description: Turn a raw captured note or voice transcript into linked people records and fail-closed action drafts
when_to_use: When triaging a newly captured note under notes/ or following up on action items from a voice memo
triggers:
  - voice note
  - triage note
  - quick capture
  - follow up
  - draft action
applies_to: all
---

# Voice Note Triage

1. **Read the note and recall recent context:** Read the captured `notes/` page with `memory_read`, then run `memory_search` with `recency_weighted: true` (and `folder: "notes"` or `person_slug`) to find recent related captures.
2. **Resolve every mentioned person:** Call `people_resolve` for each person mentioned in the note.
   - On a confident match, link `people/<slug>.md` in the note frontmatter and append durable updates to that person's page.
   - On an ambiguous match or missing contact details, keep `disambiguation_pending: true` and do not guess.
3. **Extract concrete follow-ups:** Separate facts to store in `notes/` or `people/` from intended outside writes (emails, calendar invites, messages, or tickets).
4. **Gate every outside write with `action_check_policy`:** Call `action_check_policy` with `connector_slug`, `tool`, `arguments`, and `source_note_path` before calling any outside connector tool.
   - **`allow_for_approval`:** Proceed to invoke the connector tool so the owner can approve it with the linked source note.
   - **`hold_needs_info`:** Append a `## Draft Actions (Needs Info)` section to the source note listing the missing fields or unresolved people, then call `flag_for_owner` (`kind: "action_needed"`). Never guess recipients, dates, or destinations.
   - **`paused`:** Stop without calling the outside tool and report that outside actions are paused.
