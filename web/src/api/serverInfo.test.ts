import { expect, it } from "vitest";
import {
  hasActionPolicy,
  hasChatVoiceNotes,
  hasInstanceSettings,
  hasRunsPerHour,
  hasRunUsage,
  hasRunLimits,
  hasBotFiles,
  hasBotChats,
  hasManagedBrowser,
  hasNoteRecall,
  hasPersonalSkills,
  hasPersonalTodos,
  hasQuickCapture,
  hasSlashCommands,
  hasSlashDispatch,
  hasUiBlocks,
  hasVoiceSetup,
  hasTrackers,
  hasAudioAttachments,
  hasStandaloneChatUploads,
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
  ["managed browser", 62, hasManagedBrowser],
  ["personal todos", 63, hasPersonalTodos],
  ["UI blocks", 64, hasUiBlocks],
  ["project trackers", 67, hasTrackers],
  ["audio attachments", 68, hasAudioAttachments],
  ["chat uploads", 68, hasStandaloneChatUploads],
  ["runs per hour", 69, hasRunsPerHour],
  ["run usage", 70, hasRunUsage],
  ["run limits", 71, hasRunLimits],
  ["bot files", 72, hasBotFiles],
  ["bot chats", 73, hasBotChats],
] as const)("enables %s starting at API level %i", (_, level, supported) => {
  const server = { version: null, apiLevel: level, minAppLevel: 1 };
  expect(supported(null)).toBe(false);
  expect(supported({ ...server, apiLevel: level - 1 })).toBe(false);
  expect(supported(server)).toBe(true);
  expect(supported({ ...server, apiLevel: level + 1 })).toBe(true);
});
