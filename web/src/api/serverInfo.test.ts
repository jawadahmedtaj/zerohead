import { expect, it } from "vitest";
import {
  hasActionPolicy,
  hasChatVoiceNotes,
  hasInstanceSettings,
  hasNoteRecall,
  hasPersonalSkills,
  hasQuickCapture,
  hasSlashCommands,
  hasSlashDispatch,
  hasVoiceSetup,
  hasTrackers,
} from "./serverInfo";

it.each([
  ["Quick Capture", 53, hasQuickCapture],
  ["chat voice notes", 54, hasChatVoiceNotes],
  ["action policy", 55, hasActionPolicy],
  ["note recall", 56, hasNoteRecall],
  ["personal skills", 57, hasPersonalSkills],
  ["slash catalog", 58, hasSlashCommands],
  ["slash dispatch", 59, hasSlashDispatch],
  ["instance settings", 60, hasInstanceSettings],
  ["voice setup", 61, hasVoiceSetup],
  ["project trackers", 67, hasTrackers],
] as const)("enables %s starting at API level %i", (_, level, supported) => {
  const server = { version: null, apiLevel: level, minAppLevel: 1 };
  expect(supported(null)).toBe(false);
  expect(supported({ ...server, apiLevel: level - 1 })).toBe(false);
  expect(supported(server)).toBe(true);
  expect(supported({ ...server, apiLevel: level + 1 })).toBe(true);
});
