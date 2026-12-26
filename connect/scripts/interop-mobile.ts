/**
 * The phone stage of the end-to-end run: the shared code of the phone apps (`mobile/shared`)
 * against the real `zerohead serve` and the service in the local Workers runtime.
 *
 *   pnpm --dir connect interop:mobile          runs `LiveTest` of the shared code
 *   pnpm --dir connect interop:mobile --hold   keeps both running, to try an app by hand:
 *                                              press Enter for a pairing code, Ctrl-C to stop
 *
 * Needs, for the first, what `mobile/README.md` lists. Local only, not part of CI.
 * Nothing is deployed, nothing outside this machine is contacted, and no real agent runs: every
 * agent is the stand-in program, in a home folder of its own.
 */
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import WebSocket from "ws";
import { assert, exited, freePort, repoRoot, run, sleep, startService, until, webDir } from "./interop-support.js";

type Json = Record<string, unknown>;

/** The computer's own client: a paired device on loopback, as the app in its browser is. */
class Local {
  private next = 0;
  private readonly waiting = new Map<string, { resolve: (value: Json) => void; reject: (error: Error) => void }>();

  private constructor(private readonly socket: WebSocket) {
    socket.on("message", (data) => {
      const answer = JSON.parse(String(data)) as { id?: string; ok?: boolean; result?: Json; error?: { message: string } };
      const call = answer.id ? this.waiting.get(answer.id) : undefined;
      if (!call) return;
      this.waiting.delete(answer.id!);
      if (answer.ok) call.resolve(answer.result ?? {});
      else call.reject(new Error(answer.error?.message ?? "refused"));
    });
  }

  static async open(url: string, token: string): Promise<Local> {
    const socket = new WebSocket(`${url.replace("http", "ws")}/ws`);
    await new Promise<void>((resolve, reject) => {
      socket.once("open", () => resolve());
      socket.once("error", reject);
    });
    const local = new Local(socket);
    await local.call("auth.login", { token });
    return local;
  }

  call(method: string, params?: Json): Promise<Json> {
    const id = String((this.next += 1));
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.socket.send(JSON.stringify({ id, method, ...(params ? { params } : {}) }));
    });
  }

  close(): void {
    this.socket.close();
  }
}

/** A `PATH` with only what the server needs, so no real agent tool of this machine is found or run. */
function isolatedPath(tmp: string): string {
  const bin = path.join(tmp, "bin");
  fs.mkdirSync(bin, { recursive: true });
  for (const program of ["git", "sh", "bash", "env"]) {
    const found = (process.env["PATH"] ?? "").split(path.delimiter).map((dir) => path.join(dir, program)).find((file) => fs.existsSync(file));
    if (found) fs.symlinkSync(found, path.join(bin, program));
  }
  return bin;
}

async function scenario(tmp: string, cleanups: Array<() => Promise<void>>, hold: boolean): Promise<void> {
  console.log("building zerohead, the stand-in agent and the hosted app the service serves");
  await run("cargo", ["build", "-p", "zerohead", "-p", "zerohead-fake-agent"], {
    cwd: repoRoot,
    env: { CARGO_BUILD_JOBS: "4", ...process.env },
  });
  const target = process.env["CARGO_TARGET_DIR"] ?? path.join(repoRoot, "target");
  const zhBin = path.join(target, "debug", "zerohead");
  const fakeAgent = path.join(target, "debug", "zerohead-fake-agent");
  await run("pnpm", ["--dir", webDir, "build:hosted"], { cwd: repoRoot });

  console.log("starting the service and the computer");
  const { origin } = await startService(tmp, cleanups);
  const home = path.join(tmp, "zerohead-home");
  const userHome = path.join(tmp, "user-home");
  fs.mkdirSync(userHome, { recursive: true });
  const port = await freePort();
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    HOME: userHome,
    USERPROFILE: userHome,
    PATH: isolatedPath(tmp),
    ZEROHEAD_COMPUTER_NAME: "Studio Mac",
    ZEROHEAD_CONNECT_URL: origin,
  };
  const args = (...rest: string[]) => ["--home", home, "--port", String(port), ...rest];
  const zerohead = (...rest: string[]) => run(zhBin, args(...rest), { cwd: tmp, env });
  await zerohead("harness", "connect", "claude_code", "--path", fakeAgent);
  let log = "";
  const serve = spawn(zhBin, args("serve", "--tick-ms", "200"), { cwd: tmp, env, stdio: ["ignore", "pipe", "pipe"] });
  serve.stdout.on("data", (chunk: Buffer) => (log += chunk));
  serve.stderr.on("data", (chunk: Buffer) => (log += chunk));
  cleanups.push(async () => {
    serve.kill("SIGINT");
    await Promise.race([exited(serve), sleep(15_000)]);
    serve.kill("SIGKILL");
    await exited(serve);
  });
  const url = `http://127.0.0.1:${port}`;
  await until("zerohead serve to start", 60_000, () => {
    assert(serve.exitCode === null, `zerohead serve exited early\n${log}`);
    return fetch(`${url}/api/health`).then((r) => r.ok, () => false);
  });

  const pairCode = /Pairing code:\s*([A-Z0-9-]+)/.exec(await zerohead("pair"))?.[1];
  const paired = await fetch(`${url}/api/pair`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ code: pairCode, device_name: "owner's browser" }),
  });
  const local = await Local.open(url, ((await paired.json()) as { token: string }).token);
  cleanups.push(async () => local.close());

  // Made up for this run only, on a service that is gone when it ends.
  const email = `owner-${randomUUID()}@interop.test`;
  const password = randomUUID();
  await local.call("connect.account", { mode: "sign_up", name: "Owner", email, password });
  const company = ((await local.call("companies.create", { name: "Acme Robotics" }))["company"] as { id: string }).id;
  const agent = (name: string, title: string, scenarioName: string) =>
    local.call("agents.create", {
      company_id: company,
      name,
      title,
      adapter: "claude_code",
      adapter_config: { command: fakeAgent, env: { ZEROHEAD_FAKE_SCENARIO: scenarioName } },
    });
  await agent("Ada", "Writes and answers", "text_only");
  await agent("Bo", "Asks before it acts", "ask_approval");
  const newCode = async () => {
    await until("the computer to reach the relay", 60_000, async () => {
      const status = (await local.call("connect.status"))["status"] as { relay: string };
      return status.relay === "online";
    });
    return (await local.call("connect.pair_start"))["code"] as string;
  };

  if (hold) {
    console.log(`\nservice    ${origin}\naccount    ${email}\npassword   ${password}`);
    console.log("Press Enter for a pairing code (it lasts 10 minutes and works once), Ctrl-C to stop.");
    for await (const _line of createInterface({ input: process.stdin })) console.log(`code       ${await newCode()}`);
    return;
  }

  console.log("running LiveTest of mobile/shared");
  const gradle = spawn(
    path.join(repoRoot, "mobile", process.platform === "win32" ? "gradlew.bat" : "gradlew"),
    [":shared:jvmTest", "--tests", "*LiveTest", "--rerun", "--no-configuration-cache"],
    {
      cwd: path.join(repoRoot, "mobile"),
      stdio: "inherit",
      env: {
        ...process.env,
        ZEROHEAD_LIVE_URL: origin,
        ZEROHEAD_LIVE_CODE: await newCode(),
        ZEROHEAD_LIVE_EMAIL: email,
        ZEROHEAD_LIVE_PASSWORD: password,
      },
    },
  );
  await exited(gradle);
  assert(gradle.exitCode === 0, `LiveTest failed. The computer's log ends with:\n${log.slice(-2_000)}`);
}

async function main(): Promise<void> {
  const tmp = await mkdtemp(path.join(tmpdir(), "zerohead-connect-mobile-"));
  const cleanups: Array<() => Promise<void>> = [() => rm(tmp, { recursive: true, force: true })];
  const cleanup = async () => {
    for (const step of cleanups.splice(0).reverse()) await step().catch(() => undefined);
  };
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.once(signal, () => void cleanup().finally(() => process.exit(130)));
  }
  try {
    await scenario(tmp, cleanups, process.argv.includes("--hold"));
  } finally {
    await cleanup();
  }
}

await main();
