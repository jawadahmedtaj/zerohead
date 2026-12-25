import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import path from "node:path";
import { REPO_ROOT } from "./server";

const EXE_SUFFIX = process.platform === "win32" ? ".exe" : "";
const STANDIN_BIN = path.join(REPO_ROOT, "target", "debug", "examples", `standin${EXE_SUFFIX}`);

export interface Standin {
  url: string;
  calls: string[];
  stop: () => Promise<void>;
}

/** The connectors crate's stand-in MCP server: a program on loopback that prints every call it gets. */
export async function startStandin(): Promise<Standin> {
  execFileSync("cargo", ["build", "-p", "zerohead-connectors", "--example", "standin"], {
    cwd: REPO_ROOT,
    stdio: "inherit",
    env: { ...process.env, CARGO_BUILD_JOBS: "4" },
  });
  const child: ChildProcess = spawn(STANDIN_BIN, [], { stdio: ["ignore", "pipe", "inherit"] });
  const calls: string[] = [];
  const url = await new Promise<string>((resolve, reject) => {
    let buffer = "";
    let resolved = false;
    const timer = setTimeout(() => reject(new Error("the stand-in did not start")), 20_000);
    child.stdout?.on("data", (chunk: Buffer) => {
      buffer += chunk.toString("utf8");
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        const line = buffer.slice(0, newline);
        buffer = buffer.slice(newline + 1);
        if (line.startsWith("LISTENING ")) {
          resolved = true;
          clearTimeout(timer);
          resolve(line.slice("LISTENING ".length));
        } else if (line.startsWith("CALL ")) {
          calls.push(line.slice("CALL ".length));
        }
        newline = buffer.indexOf("\n");
      }
    });
    child.once("exit", () => {
      if (!resolved) reject(new Error("the stand-in exited early"));
    });
  });
  return {
    url,
    calls,
    stop: async () => {
      if (child.exitCode !== null) return;
      await new Promise<void>((resolve) => {
        child.once("exit", () => resolve());
        child.kill("SIGTERM");
        setTimeout(() => {
          child.kill("SIGKILL");
          resolve();
        }, 3_000);
      });
    },
  };
}
