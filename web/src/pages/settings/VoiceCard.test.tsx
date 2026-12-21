import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as provider from "../../api/provider";
import type { VoiceStatus } from "../../api/types";
import { VOICE_SETTINGS_PATH } from "../../lib/settings";
import { COMPANY, renderInShell, type RpcHandlers } from "../../test/harness";
import { CONNECT_STATUS, mountHosted, SERVER_INFO } from "../../test/hostedHarness";
import { SettingsPage } from "../SettingsPage";
import { VoiceCard } from "./VoiceCard";

const presets = [
  {
    id: "base",
    file_name: "ggml-base.bin",
    label: "Base (multilingual)",
    size_bytes: 147_951_465,
    installed: false,
  },
  {
    id: "base.en",
    file_name: "ggml-base.en.bin",
    label: "Base (English)",
    size_bytes: 147_964_211,
    installed: false,
  },
  {
    id: "tiny.en",
    file_name: "ggml-tiny.en.bin",
    label: "Tiny (English)",
    size_bytes: 77_704_715,
    installed: false,
  },
];

const api: VoiceStatus = {
  mode: "api",
  provider: "openai_compatible",
  api_key_set: true,
  whisper_detected: false,
  ready: true,
  checks: [
    {
      id: "binary",
      label: "whisper-cli binary",
      status: "missing",
      message: "Not found in Zerohead's voice folder or PATH.",
      source: "none",
    },
    {
      id: "model",
      label: "GGML model",
      status: "missing",
      message: "No GGML model found.",
      source: "none",
    },
    {
      id: "ffmpeg",
      label: "ffmpeg / ffprobe (optional)",
      status: "optional",
      message: "Not found. Web WAV dictation works without ffmpeg; install ffmpeg/ffprobe for compressed Chat Bridge audio (Telegram/WhatsApp Ogg/MP4).",
      source: "none",
    },
  ],
  model_presets: presets,
  binary_install: {
    automated: true,
    method: "homebrew",
    instructions: "brew install whisper-cpp",
  },
};

const local: VoiceStatus = {
  ...api,
  mode: "local",
  whisper_detected: true,
  ready: true,
  resolved_whisper_path: "/opt/homebrew/bin/whisper-cli",
  whisper_source: "path",
  resolved_model_path: "/data/voice/models/ggml-base.bin",
  model_source: "managed",
  checks: [
    {
      id: "binary",
      label: "whisper-cli binary",
      status: "ok",
      message: "Executable verified.",
      path: "/opt/homebrew/bin/whisper-cli",
      source: "path",
    },
    {
      id: "model",
      label: "GGML model",
      status: "ok",
      message: "Valid GGML model (141.1 MiB).",
      path: "/data/voice/models/ggml-base.bin",
      source: "managed",
    },
    api.checks[2]!,
  ],
};

function mount(handlers: RpcHandlers = {}, level = 61) {
  return renderInShell({
    entry: VOICE_SETTINGS_PATH,
    routes: [{ path: "/settings/:section", element: <SettingsPage /> }],
    handlers: { "companies.list": () => ({ companies: [COMPANY] }), ...handlers },
    serverApiLevel: level,
  });
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Voice settings", () => {
  it("hides the card without requesting status below level 53", async () => {
    const { calls } = await mount({}, 52);
    await screen.findByTestId("openrouter-card");
    expect(document.getElementById("voice")).toBeNull();
    expect(calls.some(({ method }) => method.startsWith("voice."))).toBe(false);
  });

  it("starts off, saves local binary and model paths, shows diagnostics, tests and follows live changes", async () => {
    const { calls, emitInstall } = await mount({
      "voice.configure": (params) => ({ ...local, ...params }),
      "voice.test": () => ({ ok: true, message: "Verified local transcription with `whisper-cli` and `ggml-base.bin`." }),
    });
    expect(await screen.findByLabelText("Off")).toBeChecked();
    fireEvent.click(screen.getByLabelText(/Local \(whisper-cli\)/));
    expect(screen.getByText(/Audio stays on this computer/)).toBeInTheDocument();
    fireEvent.change(screen.getByPlaceholderText("whisper-cli"), { target: { value: "/bin/whisper-cli" } });
    fireEvent.change(screen.getByLabelText("Model path"), { target: { value: "/models/ggml-base.bin" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Executable verified.");
    expect(screen.getByText("Valid GGML model (141.1 MiB).")).toBeInTheDocument();
    expect(screen.getByText(/Web WAV dictation works without ffmpeg/)).toBeInTheDocument();
    expect(calls.find((c) => c.method === "voice.configure")?.params).toEqual({
      mode: "local",
      whisper_path: "/bin/whisper-cli",
      whisper_model_path: "/models/ggml-base.bin",
    });
    fireEvent.click(screen.getByRole("button", { name: "Test setup" }));
    await screen.findByText(/Verified local transcription/);
    await emitInstall("voice.changed", { status: api });
    expect(await screen.findByLabelText(/API \(OpenAI/)).toBeChecked();
    expect(screen.getByText(/Audio is sent to your configured HTTPS endpoint/)).toBeInTheDocument();
  });

  it("supports installing whisper-cli, downloading a selected model preset, live progress, cancel, and re-check", async () => {
    let statusCalls = 0;
    const { calls, emitInstall } = await mount({
      "voice.status": () => {
        statusCalls += 1;
        return { ...local, ready: false };
      },
      "voice.install": (params) => ({
        status: {
          ...local,
          install: {
            phase: "running",
            target: params.target,
            step: "Downloading ggml-base.en.bin…",
            downloaded_bytes: 52_428_800,
            total_bytes: 147_964_211,
            percent: 35,
          },
        },
      }),
      "voice.install_cancel": () => ({
        cancelled: true,
        status: {
          ...local,
          install: {
            phase: "cancelled",
            target: "model",
            message: "Voice install was cancelled.",
          },
        },
      }),
    });

    await screen.findByLabelText("Managed model");
    fireEvent.change(screen.getByLabelText("Managed model"), { target: { value: "base.en" } });
    fireEvent.click(screen.getByRole("button", { name: /Download model/ }));

    await screen.findByText("Downloading ggml-base.en.bin…");
    expect(calls.find((c) => c.method === "voice.install")?.params).toEqual({
      target: "model",
      model_preset: "base.en",
    });
    expect(screen.getByText(/35%/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Test setup" })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await screen.findByText("Voice install was cancelled.");
    expect(calls.some((c) => c.method === "voice.install_cancel")).toBe(true);

    // Live completion event updates status cleanly.
    await emitInstall("voice.changed", {
      status: {
        ...local,
        install: { phase: "succeeded", target: "binary", message: "Installed whisper-cli." },
      },
    });
    await screen.findByText("Installed whisper-cli.");

    const beforeRecheck = statusCalls;
    fireEvent.click(screen.getByRole("button", { name: /Re-check/ }));
    await waitFor(() => expect(statusCalls).toBeGreaterThan(beforeRecheck));
  });

  it("shows copyable manual instructions when automated binary install is unavailable", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    await mount({
      "voice.status": () => ({
        ...api,
        mode: "local",
        ready: false,
        binary_install: {
          automated: false,
          instructions: "brew install whisper-cpp",
        },
      }),
    });
    await screen.findByText("brew install whisper-cpp");
    expect(screen.queryByRole("button", { name: /Install whisper-cli/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Copy instructions/ }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("brew install whisper-cpp"));
  });

  it("enables testing again after reverting edits to the saved settings", async () => {
    const path = "/bin/whisper-cli";
    await mount({ "voice.status": () => ({ ...local, whisper_path: path }) });
    const input = await screen.findByLabelText("Binary path");
    const test = screen.getByRole("button", { name: "Test setup" });
    fireEvent.change(input, { target: { value: "/other" } });
    expect(test).toBeDisabled();
    fireEvent.change(input, { target: { value: " " + path + " " } });
    expect(test).toBeEnabled();
    fireEvent.click(screen.getByLabelText("Off"));
    expect(test).toBeDisabled();
    fireEvent.click(screen.getByLabelText(/Local \(whisper-cli\)/));
    expect(test).toBeEnabled();
  });

  it("omits unchanged keys, accepts a write-only replacement and explicitly clears it", async () => {
    const { calls } = await mount({
      "voice.status": () => api,
      "voice.configure": ({ clear_api_key }) => ({ ...api, api_key_set: !clear_api_key }),
    });
    const changes = () => calls.filter((c) => c.method === "voice.configure").map((c) => c.params);
    const save = () => fireEvent.click(screen.getByRole("button", { name: "Save" }));
    const url = "https://example.test/transcribe";
    fireEvent.change(await screen.findByLabelText("Endpoint URL"), { target: { value: url } });
    save();
    await screen.findByText("Voice settings saved.");
    expect(changes()).toEqual([{ mode: "api", provider: api.provider, api_url: url }]);
    fireEvent.click(screen.getByRole("button", { name: "Replace key" }));
    const key = screen.getByLabelText("API key");
    expect(key).toHaveAttribute("type", "password");
    fireEvent.change(key, { target: { value: "test-value" } });
    save();
    await waitFor(() => expect(screen.queryByLabelText("API key")).toBeNull());
    expect(changes()[1]).toMatchObject({ api_key: "test-value" });
    expect(document.body.textContent).not.toContain("test-value");
    fireEvent.click(screen.getByRole("button", { name: "Clear key" }));
    expect(await screen.findByLabelText("API key")).toHaveValue("");
    expect(changes()[2]).toEqual({ clear_api_key: true });
  });

  it.each(["hosted", "remote"])("shows read-only diagnostics on a %s connection without mutating controls", async (kind) => {
    if (kind === "hosted") {
      const view = mountHosted(<VoiceCard />, {
        respond: (method) => {
          if (method === "connect.status") {
            return { status: CONNECT_STATUS, server: { ...SERVER_INFO, api_level: 61 } };
          }
          if (method === "voice.status") return local;
        },
      });
      await view.open();
    } else {
      const original = provider.useApi;
      vi.spyOn(provider, "useApi").mockImplementation(() => ({ ...original(), isRemote: true }));
      await mount({ "voice.status": () => local });
    }
    await screen.findByText("Change voice settings on this computer.");
    expect(screen.getByText("Executable verified.")).toBeInTheDocument();
    expect(screen.getByText("Valid GGML model (141.1 MiB).")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", {
        name: /^(Save|Test setup|Clear key|Install whisper-cli|Download model|Re-check)$/,
      }),
    ).toBeNull();
    expect(screen.queryByLabelText("API key")).toBeNull();
  });

  it("stays backward-compatible with API level 53..60 servers", async () => {
    const { calls } = await mount(
      {
        "voice.status": () => ({
          mode: "local",
          provider: "openai_compatible",
          api_key_set: false,
          whisper_detected: true,
          ready: false,
          checks: [],
          model_presets: [],
        }),
        "voice.configure": (params) => ({
          mode: "local",
          provider: "openai_compatible",
          api_key_set: false,
          whisper_detected: true,
          ready: false,
          checks: [],
          model_presets: [],
          ...params,
        }),
      },
      60,
    );
    await screen.findByText("whisper-cli detected");
    expect(screen.queryByLabelText("Model path")).toBeNull();
    expect(screen.queryByRole("button", { name: /Download model/ })).toBeNull();
    fireEvent.change(screen.getByLabelText("Binary path"), { target: { value: "/bin/whisper-cli" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Voice settings saved.");
    expect(calls.find((c) => c.method === "voice.configure")?.params).toEqual({
      mode: "local",
      whisper_path: "/bin/whisper-cli",
    });
  });
});
