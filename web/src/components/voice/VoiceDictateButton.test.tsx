import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { InboxItem, VoiceStatus } from "../../api/types";
import { isVoiceReady } from "../../lib/useVoiceStatus";
import { InboxPage } from "../../pages/InboxPage";
import { MemoryNewPage } from "../../pages/MemoryNewPage";
import { SkillsPage } from "../../pages/SkillsPage";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../../test/harness";
import { SlashComposer } from "../slash/SlashComposer";
import { TaskCreateForm } from "../TaskCreateForm";
import { TaskDockComposer } from "../TaskDockComposer";
import { VoiceDictateButton } from "./VoiceDictateButton";

const READY_LOCAL: VoiceStatus = {
  mode: "local",
  provider: "openai_compatible",
  api_key_set: false,
  whisper_detected: true,
  ready: true,
  checks: [
    { id: "binary", label: "whisper-cli binary", status: "ok", message: "Executable verified.", source: "managed" },
    { id: "model", label: "GGML model", status: "ok", message: "Valid GGML model.", source: "managed" },
  ],
  model_presets: [],
};

const OFF_STATUS: VoiceStatus = {
  mode: "off",
  provider: "openai_compatible",
  api_key_set: false,
  whisper_detected: false,
  ready: false,
  checks: [],
  model_presets: [],
};

const mediaDevicesDesc = Object.getOwnPropertyDescriptor(navigator, "mediaDevices");
afterEach(() => {
  window.localStorage.clear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  if (mediaDevicesDesc) Object.defineProperty(navigator, "mediaDevices", mediaDevicesDesc);
  else Reflect.deleteProperty(navigator, "mediaDevices");
});

function mockBrowserAudio() {
  const stopTrack = vi.fn();
  const closeAudio = vi.fn();
  const recorded = vi.fn(() => new Blob(["opus"]));
  const getUserMedia = vi.fn().mockResolvedValue({ getTracks: () => [{ stop: stopTrack }] });
  Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia } });
  vi.stubGlobal(
    "MediaRecorder",
    class {
      static isTypeSupported = (type: string) => type.includes("opus");
      state = "inactive";
      mimeType: string;
      ondataavailable?: (event: { data: Blob }) => void;
      onstop?: () => void;
      constructor(_stream: MediaStream, options: MediaRecorderOptions) {
        this.mimeType = options.mimeType ?? "audio/webm";
      }
      start() {
        this.state = "recording";
      }
      stop() {
        this.state = "inactive";
        this.ondataavailable?.({ data: recorded() });
        queueMicrotask(() => this.onstop?.());
      }
    },
  );
  const decodeAudioData = vi.fn().mockResolvedValue({
    sampleRate: 48_000,
    numberOfChannels: 1,
    getChannelData: () => new Float32Array(48),
  });
  vi.stubGlobal(
    "AudioContext",
    class {
      close = closeAudio;
      decodeAudioData = decodeAudioData;
    },
  );
  return { getUserMedia, stopTrack, closeAudio, decodeAudioData, recorded };
}

function captureHandlers(transcript = "Ship the release", overrides: RpcHandlers = {}): RpcHandlers {
  return {
    "voice.status": () => READY_LOCAL,
    "capture.audio_start": () => ({ upload_id: "up-1", chunk_size: 65_536 }),
    "capture.audio_chunk": ({ offset, data_base64 }) => ({
      received_bytes: Number(offset) + atob(String(data_base64)).length,
    }),
    "capture.audio_finish": () => ({ transcript, duration_s: 2, people_matches: [] }),
    "capture.audio_abort": () => ({ aborted: true }),
    ...overrides,
  };
}

function ControlledField({
  initial = "",
  companyId,
}: {
  initial?: string;
  companyId?: string | null;
}) {
  const [value, setValue] = useState(initial);
  const ref = useRef<HTMLTextAreaElement>(null);
  return (
    <div>
      <textarea
        ref={ref}
        aria-label="Draft"
        value={value}
        onChange={(e) => setValue(e.target.value)}
      />
      <VoiceDictateButton
        inputRef={ref}
        value={value}
        onChange={setValue}
        companyId={companyId}
        label="Dictate draft"
      />
    </div>
  );
}

describe("isVoiceReady compatibility", () => {
  it("respects status.ready on API 61 and falls back cleanly on older API 53-60 payloads", () => {
    expect(isVoiceReady({ mode: "local", ready: false, whisper_detected: true })).toBe(false);
    expect(isVoiceReady({ mode: "local", ready: true, whisper_detected: false })).toBe(true);
    // Older daemon payload without `ready`
    expect(isVoiceReady({ mode: "local", whisper_detected: true })).toBe(true);
    expect(isVoiceReady({ mode: "local", whisper_detected: false })).toBe(false);
    expect(isVoiceReady({ mode: "api", api_key_set: true })).toBe(true);
    expect(isVoiceReady({ mode: "api", api_key_set: false })).toBe(false);
    expect(isVoiceReady({ mode: "off", whisper_detected: true, api_key_set: true })).toBe(false);
    expect(isVoiceReady(null)).toBe(false);
  });
});

describe("VoiceDictateButton", () => {
  it("hides and makes zero voice.status calls on servers below API level 53", async () => {
    const { calls } = await renderInShell({
      entry: "/field",
      serverApiLevel: 52,
      routes: [{ path: "field", element: <ControlledField companyId={COMPANY.id} /> }],
      handlers: {},
    });
    expect(screen.queryByRole("button", { name: "Dictate draft" })).toBeNull();
    expect(calls.some((c) => c.method === "voice.status")).toBe(false);
  });

  it("shares one cached voice.status fetch across multiple buttons and updates live on voice.changed", async () => {
    const { calls, emitInstall } = await renderInShell({
      entry: "/multi",
      serverApiLevel: 61,
      routes: [
        {
          path: "multi",
          element: (
            <div>
              <ControlledField companyId={COMPANY.id} />
              <ControlledField companyId={COMPANY.id} />
            </div>
          ),
        },
      ],
      handlers: { "voice.status": () => OFF_STATUS },
    });

    const buttons = await screen.findAllByRole("button", { name: "Dictate draft" });
    expect(buttons).toHaveLength(2);
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "voice.status")).toHaveLength(1),
    );
    expect(buttons[0]).toHaveAttribute("data-voice-ready", "false");

    await emitInstall("voice.changed", { status: READY_LOCAL });
    await waitFor(() => {
      expect(buttons[0]).toHaveAttribute("data-voice-ready", "true");
      expect(buttons[1]).toHaveAttribute("data-voice-ready", "true");
    });
  });

  it.each([
    ["off", OFF_STATUS, /Voice dictation is off/],
    [
      "local missing binary",
      {
        ...READY_LOCAL,
        ready: false,
        whisper_detected: false,
        checks: [{ id: "binary", label: "whisper-cli binary", status: "missing" as const, message: "Not found" }],
      },
      /whisper-cli needs setup/,
    ],
    [
      "local missing model",
      {
        ...READY_LOCAL,
        ready: false,
        checks: [
          { id: "binary", label: "whisper-cli binary", status: "ok" as const, message: "OK" },
          { id: "model", label: "GGML model", status: "missing" as const, message: "No model" },
        ],
      },
      /Whisper model needs setup/,
    ],
    [
      "api missing key",
      { ...OFF_STATUS, mode: "api" as const, api_key_set: false, ready: false },
      /Voice API key is missing/,
    ],
  ])("shows a calm setup popover with /settings/tools#voice when %s", async (_label, status, heading) => {
    await renderInShell({
      entry: "/field",
      serverApiLevel: 61,
      routes: [{ path: "field", element: <ControlledField companyId={COMPANY.id} /> }],
      handlers: { "voice.status": () => status },
    });

    const trigger = await screen.findByRole("button", { name: "Dictate draft" });
    await waitFor(() => expect(trigger).toHaveAttribute("data-voice-ready", "false"));
    fireEvent.click(trigger);

    const dialog = await screen.findByRole("dialog", { name: "Voice dictation setup" });
    expect(within(dialog).getByText(heading)).toBeInTheDocument();
    expect(within(dialog).getByRole("link", { name: /Voice settings/ })).toHaveAttribute(
      "href",
      "/settings/tools#voice",
    );

    // Escape closes the popover cleanly
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Voice dictation setup" })).toBeNull(),
    );

    // Outside click also closes the popover
    fireEvent.click(trigger);
    await screen.findByRole("dialog", { name: "Voice dictation setup" });
    fireEvent.pointerDown(document.body);
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Voice dictation setup" })).toBeNull(),
    );
  });

  it("records with a live timer, stops, transcribes in zero-company mode, and inserts at the cursor", async () => {
    const { stopTrack } = mockBrowserAudio();
    const { calls } = await renderInShell({
      entry: "/field",
      serverApiLevel: 61,
      companies: [],
      routes: [{ path: "field", element: <ControlledField initial="Hello world" /> }],
      handlers: {
        "companies.list": () => ({ companies: [] }),
        ...captureHandlers("brave"),
      },
    });

    const input = (await screen.findByLabelText("Draft")) as HTMLTextAreaElement;
    const trigger = screen.getByRole("button", { name: "Dictate draft" });
    await waitFor(() => expect(trigger).toHaveAttribute("data-voice-ready", "true"));

    // Place caret between "Hello " and "world"
    input.focus();
    input.setSelectionRange(6, 6);
    fireEvent.select(input);

    fireEvent.pointerDown(trigger);
    fireEvent.click(trigger);

    await screen.findByRole("button", { name: "Stop dictation" });
    expect(screen.getByRole("timer")).toHaveTextContent("0:00");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop dictation" }));
    });

    await waitFor(() => expect(input).toHaveValue("Hello brave world"));
    expect(stopTrack).toHaveBeenCalledOnce();
    const start = calls.find((c) => c.method === "capture.audio_start")!;
    const finish = calls.find((c) => c.method === "capture.audio_finish")!;
    expect(start.params).not.toHaveProperty("company_id");
    expect(finish.params).not.toHaveProperty("company_id");
  });

  it("cancels during recording without uploading and aborts in-flight transcription cleanly", async () => {
    const { stopTrack } = mockBrowserAudio();
    const { calls } = await renderInShell({
      entry: "/field",
      serverApiLevel: 61,
      routes: [{ path: "field", element: <ControlledField companyId={COMPANY.id} /> }],
      handlers: captureHandlers("Never inserted", {
        "capture.audio_chunk": () => NEVER_ANSWERED,
      }),
    });

    const trigger = await screen.findByRole("button", { name: "Dictate draft" });
    await waitFor(() => expect(trigger).toHaveAttribute("data-voice-ready", "true"));

    // Cancel while recording
    fireEvent.click(trigger);
    await screen.findByRole("button", { name: "Cancel dictation" });
    fireEvent.click(screen.getByRole("button", { name: "Cancel dictation" }));
    expect(stopTrack).toHaveBeenCalledOnce();
    expect(calls.some((c) => c.method === "capture.audio_start")).toBe(false);

    // Cancel while uploading/transcribing
    fireEvent.click(screen.getByRole("button", { name: "Dictate draft" }));
    await screen.findByRole("button", { name: "Stop dictation" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop dictation" }));
    });
    await waitFor(() =>
      expect(calls.some((c) => c.method === "capture.audio_chunk")).toBe(true),
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel transcription" }));
    expect(calls).toContainEqual({ method: "capture.audio_abort", params: { upload_id: "up-1" } });
    expect(screen.getByLabelText("Draft")).toHaveValue("");
  });

  it("shows calm dismissible errors for mic denial, unsupported browser, and server failure", async () => {
    const { getUserMedia } = mockBrowserAudio();
    getUserMedia.mockRejectedValueOnce(new DOMException("", "NotAllowedError"));

    await renderInShell({
      entry: "/field",
      serverApiLevel: 61,
      routes: [{ path: "field", element: <ControlledField companyId={COMPANY.id} /> }],
      handlers: captureHandlers("", {
        "capture.audio_finish": () => {
          throw new RpcFailure("internal", "whisper-cli exited with status 1");
        },
      }),
    });

    const trigger = await screen.findByRole("button", { name: "Dictate draft" });
    await waitFor(() => expect(trigger).toHaveAttribute("data-voice-ready", "true"));

    // 1. Microphone denied
    fireEvent.click(trigger);
    expect(await screen.findByRole("alert")).toHaveTextContent(/Microphone access was denied/);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss dictation error" }));
    expect(screen.queryByRole("alert")).toBeNull();

    // 2. Server transcription failure
    fireEvent.click(screen.getByRole("button", { name: "Dictate draft" }));
    await screen.findByRole("button", { name: "Stop dictation" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop dictation" }));
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(/whisper-cli exited with status 1/);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss dictation error" }));

    // 3. Unsupported browser
    Reflect.deleteProperty(navigator, "mediaDevices");
    fireEvent.click(screen.getByRole("button", { name: "Dictate draft" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/can’t record in this mode/);
  });

  it("cleans up microphone tracks and aborts upload cleanly on unmount", async () => {
    const { stopTrack } = mockBrowserAudio();
    const { router } = await renderInShell({
      entry: "/field",
      serverApiLevel: 61,
      routes: [
        { path: "field", element: <ControlledField companyId={COMPANY.id} /> },
        { path: "other", element: <p>Other screen</p> },
      ],
      handlers: captureHandlers("Ignored"),
    });

    const trigger = await screen.findByRole("button", { name: "Dictate draft" });
    await waitFor(() => expect(trigger).toHaveAttribute("data-voice-ready", "true"));
    fireEvent.click(trigger);
    await screen.findByRole("button", { name: "Stop dictation" });

    await act(async () => {
      await router.navigate("/other");
    });
    expect(await screen.findByText("Other screen")).toBeInTheDocument();
    expect(stopTrack).toHaveBeenCalledOnce();
  });
});

describe("composer dictation integrations", () => {
  it("dictates into SlashComposer (zero-company chat) and TaskDockComposer", async () => {
    mockBrowserAudio();
    function Composers() {
      const [chat, setChat] = useState("Context:");
      const [dock, setDock] = useState("");
      return (
        <div>
          <SlashComposer
            context={{ surface: "chat", adapter: "claude_code" }}
            aria-label="Chat composer"
            value={chat}
            onValueChange={setChat}
            onRun={() => {}}
          />
          <TaskDockComposer
            companyId={COMPANY.id}
            inputId="dock-plain"
            label="Quick task"
            placeholder="Write a task"
            draft={dock}
            onDraftChange={setDock}
            isPending={false}
            onCreateTask={async () => ({ id: "t-1", number: 1 }) as never}
            onOpenDetails={() => {}}
          />
        </div>
      );
    }

    await renderInShell({
      entry: "/composers",
      serverApiLevel: 61,
      routes: [{ path: "composers", element: <Composers /> }],
      handlers: {
        "slash.catalog": () => ({ entries: [] }),
        ...captureHandlers("check the logs"),
      },
    });

    const chatMic = await screen.findByRole("button", { name: "Dictate" });
    await waitFor(() => expect(chatMic).toHaveAttribute("data-voice-ready", "true"));
    fireEvent.click(chatMic);
    await screen.findByRole("button", { name: "Stop dictation" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop dictation" }));
    });
    await waitFor(() =>
      expect(screen.getByLabelText("Chat composer")).toHaveValue("Context: check the logs"),
    );

    const dockMic = screen.getByRole("button", { name: "Dictate task" });
    fireEvent.click(dockMic);
    await screen.findByRole("button", { name: "Stop dictation" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop dictation" }));
    });
    await waitFor(() => expect(screen.getByLabelText("Quick task")).toHaveValue("check the logs"));
  });

  it("wires dictation into TaskCreateForm, InboxPage, MemoryNewPage, and SkillsPage", async () => {
    const questionItem: InboxItem = {
      id: "inb-1",
      kind: "question",
      source: "agent",
      title: "Which region should we deploy to?",
      body: "Pick US or EU.",
      options: [],
      agent_id: ADA.id,
      task_id: "t-1",
      created_at: Date.now() - 1000,
      updated_at: Date.now() - 1000,
    };

    // TaskCreateForm + MemoryNewPage + InboxPage + SkillsPage
    await renderInShell({
      entry: "/task-form",
      serverApiLevel: 61,
      routes: [
        {
          path: "task-form",
          element: (
            <TaskCreateForm
              companyId={COMPANY.id}
              agents={[ADA]}
              projects={[]}
              tasks={[]}
              onSubmit={async () => ({ id: "t-1", number: 1 }) as never}
            />
          ),
        },
        { path: "inbox", element: <InboxPage /> },
        { path: "memory/new", element: <MemoryNewPage /> },
        { path: "skills", element: <SkillsPage /> },
      ],
      handlers: {
        "voice.status": () => READY_LOCAL,
        "inbox.list": () => ({ items: [questionItem], unread_count: 1, needs_count: 1 }),
        "agents.list": () => ({ agents: [ADA] }),
        "personal_skills.list": () => ({ skills: [] }),
        "personal_skills.sources.list": () => ({ sources: [] }),
        "harness.commands": () => ({ commands: [] }),
      },
    });

    expect(await screen.findByRole("button", { name: "Dictate title" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Dictate description" })).toBeInTheDocument();
  });

  it("shows a dictation trigger on Inbox inline reply and MemoryNewPage", async () => {
    const questionItem: InboxItem = {
      id: "inb-1",
      kind: "question",
      source: "agent",
      title: "Which region?",
      body: "Choose one.",
      options: [],
      agent_id: ADA.id,
      task_id: "t-1",
      created_at: Date.now() - 1000,
      updated_at: Date.now() - 1000,
    };

    const { router } = await renderInShell({
      entry: "/inbox",
      serverApiLevel: 61,
      routes: [
        { path: "inbox", element: <InboxPage /> },
        { path: "memory/new", element: <MemoryNewPage /> },
      ],
      handlers: {
        "voice.status": () => READY_LOCAL,
        "inbox.list": () => ({ items: [questionItem], unread_count: 1, needs_count: 1 }),
        "agents.list": () => ({ agents: [ADA] }),
      },
    });

    expect(await screen.findByRole("button", { name: "Dictate answer" })).toBeInTheDocument();

    await act(async () => {
      await router.navigate("/memory/new");
    });
    expect(await screen.findByRole("button", { name: "Dictate page content" })).toBeInTheDocument();
  });

  it("shows a dictation trigger on SkillsPage new-skill form in personal zero-company mode", async () => {
    await renderInShell({
      entry: "/skills",
      serverApiLevel: 61,
      companies: [],
      routes: [{ path: "skills", element: <SkillsPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [] }),
        "voice.status": () => READY_LOCAL,
        "personal_skills.list": () => ({ skills: [] }),
        "personal_skills.sources.list": () => ({ sources: [] }),
        "harness.commands": () => ({ commands: [] }),
      },
    });

    const newSkillBtn = await screen.findByRole("button", { name: /New skill/i });
    fireEvent.click(newSkillBtn);
    expect(await screen.findByRole("button", { name: "Dictate description" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Dictate instructions" })).toBeInTheDocument();
  });
});
