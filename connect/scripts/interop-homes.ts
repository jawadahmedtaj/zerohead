/**
 * Whole computers for the journeys of `interop-accounts.ts`: a person's own folder, the programs an
 * app or an installer puts there, and zerohead as a real background service of this user.
 *
 * Every service is a test one, as in `crates/cli/tests/app.rs` and `scripts/test-update.sh`: a name of
 * its own with this process's number in it, in runtime mode, on a free port, with its program and data
 * in a temporary folder. Nothing here ever names the service `zerohead`, `~/.local` or port 4747, and
 * what is left is removed by those exact names at the end of each step.
 */
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { WebSocket } from "ws";
import { assert, freePort, repoRoot, run, until } from "./interop-support.js";

type Json = Record<string, unknown>;

/**
 * What people have today: the last release from before there were accounts with a list, and an older
 * one, each with the SHA-256 that its GitHub release names.
 */
const RELEASED: Record<string, string> = {
  "0.41.0": "b09d3a9f482ff6c20a23616aca6b36dc87e610da1999b3c5787e793e8b0b8c49",
  "0.37.0": "a566d3bd353accddddc9ebec2dceaefaf0bb25894115c9278d0a874be99d6f88",
};
/** What the program built here calls itself, because its own version is still the released one. */
const NEXT = "0.51.0";
const PLATFORM = "linux-x86_64";
/** What `install.sh` and the services of these computers need beside the agent. */
const SYSTEM = ["systemctl", "systemd-run", "journalctl", "awk", "cat", "chmod", "cp", "curl", "cut", "dirname", "grep", "gzip", "head", "id", "ls", "mkdir", "mktemp", "mv", "rm", "sed", "sha256sum", "tail", "tar", "tr", "uname"];

export interface Home {
  name: string;
  /** The person's own folder, their `HOME`. */
  user: string;
  data: string;
  port: number;
  unit: string;
  env: NodeJS.ProcessEnv;
  /** For the old protocol: a device that was paired with the code of this computer. */
  token?: string;
}

const target = () => process.env["CARGO_TARGET_DIR"] ?? path.join(repoRoot, "target");

/** The released program itself. Of all that this run does, only these downloads leave the computer. */
async function released(tmp: string, version: string): Promise<string> {
  const name = `zerohead-${version}-${PLATFORM}`;
  const archive = path.join(tmp, `${name}.tar.gz`);
  console.log(`getting zerohead ${version} as it was released`);
  await run("curl", ["--proto", "=https", "--retry", "3", "-fsSL", "-A", "zerohead-tests", "-o", archive, `https://zerohead.app/download/releases/${version}/${name}.tar.gz`], { cwd: tmp });
  const sum = createHash("sha256").update(fs.readFileSync(archive)).digest("hex");
  assert(sum === RELEASED[version], `the archive of ${version} is not the one of its release: ${sum}`);
  await run("tar", ["-xzf", archive, "-C", tmp], { cwd: tmp });
  return path.join(tmp, name, "zerohead");
}

export class Homes {
  private readonly homes = new Map<string, Home>();
  private made = 0;

  private constructor(
    private readonly tmp: string,
    private readonly origin: string,
    /** Only what a computer needs, and `claude`, which is the stand-in agent. */
    private readonly tools: string,
    private readonly agent: string,
    /** What is packed with the desktop app: zerohead and the program with the approval key. */
    private readonly packed: string,
    /** The released programs by version. */
    private readonly old: Map<string, string>,
    /** Where `install.sh` finds the next release. */
    private readonly downloads: string,
  ) {}

  /** Builds and gets everything, and serves the next release on loopback. */
  static async prepare(tmp: string, origin: string, bin: string, cleanups: Array<() => Promise<void>>): Promise<Homes> {
    assert(process.platform === "linux", "the journeys need Linux with systemd");
    await run("systemctl", ["--user", "show-environment"], { cwd: tmp }).catch(() => {
      throw new Error("the journeys need a service manager for this user (systemctl --user)");
    });
    const old = new Map<string, string>();
    for (const version of Object.keys(RELEASED)) old.set(version, await released(tmp, version));
    // The updater is in it, as in a release, and it looks at an address of this run (`crates/cli/src/test_update.rs`).
    await run("cargo", ["build", "-p", "zerohead", "--features", "updater,test-update", "-p", "zerohead-fake-agent", "-p", "zerohead-presence"], { cwd: repoRoot });
    const agent = path.join(target(), "debug", "zerohead-fake-agent");
    const next = path.join(tmp, "zerohead-next");
    await run("strip", ["-o", next, path.join(target(), "debug", "zerohead")], { cwd: repoRoot });

    const folder = path.join(tmp, "release");
    const server = http.createServer((req, res) => {
      const file = path.join(folder, path.normalize(decodeURIComponent((req.url ?? "/").split("?")[0]!)));
      if (!file.startsWith(folder) || !fs.existsSync(file) || !fs.statSync(file).isFile()) return void res.writeHead(404).end();
      res.writeHead(200, { "content-length": fs.statSync(file).size });
      fs.createReadStream(file).pipe(res);
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    cleanups.push(async () => void server.close());
    const downloads = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const program = (to: string) => {
      fs.mkdirSync(path.dirname(to), { recursive: true });
      fs.copyFileSync(next, to);
      fs.appendFileSync(to, `\nzerohead-test-update\nversion=${NEXT}\nurl=${downloads}\nkey=${"0".repeat(64)}\n`);
      fs.chmodSync(to, 0o755);
    };

    const packed = path.join(tmp, "packed");
    program(path.join(packed, "zerohead"));
    fs.copyFileSync(path.join(target(), "debug", "zerohead-presence"), path.join(packed, "zerohead-presence"));

    const name = `zerohead-${NEXT}-${PLATFORM}`;
    program(path.join(tmp, "stage", name, "zerohead"));
    fs.copyFileSync(path.join(repoRoot, "LICENSE"), path.join(tmp, "stage", name, "LICENSE"));
    const release = path.join(folder, "releases", NEXT);
    fs.mkdirSync(release, { recursive: true });
    fs.mkdirSync(path.join(folder, "latest"), { recursive: true });
    await run("tar", ["-C", path.join(tmp, "stage"), "-czf", path.join(release, `${name}.tar.gz`), name], { cwd: tmp });
    const sum = (await run("sha256sum", [path.join(release, `${name}.tar.gz`)], { cwd: tmp })).split(" ")[0]!;
    fs.writeFileSync(path.join(release, `${name}.tar.gz.sha256`), `${sum}  ${name}.tar.gz\n`);
    fs.writeFileSync(path.join(folder, "latest", PLATFORM), `version=${NEXT}\nfile=${name}.tar.gz\nsha256=${sum}\n`);

    const tools = path.join(tmp, "tools");
    fs.cpSync(bin, tools, { recursive: true, verbatimSymlinks: true });
    for (const one of SYSTEM) {
      const found = ["/usr/bin", "/bin"].map((folder) => path.join(folder, one)).find((file) => fs.existsSync(file));
      if (found) fs.symlinkSync(found, path.join(tools, one));
    }
    fs.symlinkSync(agent, path.join(tools, "claude"));
    const homes = new Homes(tmp, origin, tools, agent, packed, old, downloads);
    cleanups.push(() => homes.clear());
    return homes;
  }

  get(name: unknown): Home | undefined {
    return this.homes.get(String(name));
  }

  private of(body: Json): Home {
    const home = this.get(body["server"]);
    assert(home, `there is no computer ${String(body["server"])}`);
    return home;
  }

  private systemctl(...args: string[]): Promise<string> {
    return run("systemctl", ["--user", ...args], { cwd: this.tmp });
  }

  /** What the service of this computer is started with, beside its own file, which zerohead writes. */
  private extras(home: Home): string {
    return path.join(process.env["XDG_RUNTIME_DIR"] ?? "/nowhere", "systemd", "user", `${home.unit}.service.d`);
  }

  private async health(home: Home): Promise<string | null> {
    return fetch(`http://127.0.0.1:${home.port}/api/health`)
      .then(async (answer) => (answer.ok ? String(((await answer.json()) as Json)["version"]) : null))
      .catch(() => null);
  }

  private async exec(home: Home, program: string, args: string[]): Promise<{ code: number; out: string; err: string }> {
    return new Promise((resolve, reject) => {
      const child = spawn(program, args, { cwd: home.user, env: home.env, stdio: ["ignore", "pipe", "pipe"] });
      let out = "";
      let err = "";
      child.stdout.on("data", (chunk: Buffer) => (out += chunk));
      child.stderr.on("data", (chunk: Buffer) => (err += chunk));
      child.on("error", reject);
      child.on("close", (code) => resolve({ code: code ?? -1, out, err }));
    });
  }

  private async well(home: Home, program: string, ...args: string[]): Promise<string> {
    const { code, out, err } = await this.exec(home, program, args);
    assert(code === 0, `${path.basename(program)} ${args.join(" ")} ended with ${code}:\n${out}\n${err}`);
    return out;
  }

  async start(home: Home): Promise<void> {
    await this.systemctl("start", `${home.unit}.service`);
    await until(`${home.name} to answer`, 60_000, async () => (await this.health(home)) !== null);
  }

  /** As when the computer is switched off. */
  async stop(home: Home): Promise<void> {
    await this.systemctl("stop", `${home.unit}.service`);
  }

  /** What went wrong is in there. */
  async logs(): Promise<string> {
    const all: string[] = [];
    for (const home of this.homes.values()) {
      for (const unit of [home.unit, `${home.unit}-update`, `${home.unit}-remove`]) {
        const said = await run("journalctl", ["--user", "-u", `${unit}.service`, "-n", "60", "--no-pager", "-o", "cat"], { cwd: this.tmp }).catch(String);
        if (said.trim() && !said.includes("-- No entries --")) all.push(`--- ${home.name}, ${unit}\n${said.slice(-5_000)}`);
      }
      const logs = path.join(home.data, "logs");
      for (const file of fs.existsSync(logs) ? fs.readdirSync(logs) : []) all.push(`--- ${home.name}, logs/${file}\n${fs.readFileSync(path.join(logs, file), "utf8").slice(-3_000)}`);
    }
    return all.join("\n");
  }

  /** Every service of the step that is over, by its exact name. */
  async clear(): Promise<void> {
    const quietly = (...args: string[]) => this.systemctl(...args).then(() => undefined, () => undefined);
    for (const home of this.homes.values()) {
      const units = [`${home.unit}-update.service`, `${home.unit}-remove.service`, `${home.unit}.service`];
      for (const unit of units) await quietly("stop", unit);
      await quietly("disable", "--runtime", `${home.unit}.service`);
      fs.rmSync(this.extras(home), { recursive: true, force: true });
      fs.rmSync(this.extras(home).replace(/\.d$/, ""), { force: true });
      await quietly("daemon-reload");
      for (const unit of units) await quietly("reset-failed", unit);
    }
    this.homes.clear();
  }

  /** What the test asks for, beside what `interop-accounts.ts` does for every step. */
  readonly does: Record<string, (body: Json) => Promise<Json> | Json> = {
    /** A computer without zerohead. */
    home: async (body) => {
      const name = String(body["server"]);
      const unit = `zerohead-journey-${process.pid}-${++this.made}`;
      const user = path.join(this.tmp, unit);
      fs.mkdirSync(user, { recursive: true });
      let port = await freePort();
      while (port === 4747) port = await freePort();
      // Its terminal finds only what this run gives it.
      const shell = path.join(this.tmp, `${unit}-shell`);
      fs.writeFileSync(shell, `#!/bin/sh\necho Welcome\nPATH='${this.tools}'\neval "$2"\n`, { mode: 0o755 });
      const own = {
        HOME: user,
        ZEROHEAD_COMPUTER_NAME: name,
        ZEROHEAD_CONNECT_URL: this.origin,
        ZEROHEAD_TELEMETRY: "0",
        TZ: "UTC",
      };
      const env: NodeJS.ProcessEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("ZEROHEAD_") && (!key.startsWith("XDG_") || key === "XDG_RUNTIME_DIR")));
      Object.assign(env, own, { SHELL: shell, PATH: this.tools, ZEROHEAD_PORT: String(port), ZEROHEAD_SERVICE_NAME: unit, ZEROHEAD_SERVICE_RUNTIME: "1" });
      const home: Home = { name, user, data: path.join(user, ".local", "share", "zerohead"), port, unit, env };
      this.homes.set(name, home);
      // The manager starts the service in the real home of this user, with the real addresses, unless it is told.
      const lines = Object.entries({ ...own, ZEROHEAD_TICK_MS: "200" }).map(([key, value]) => `Environment="${key}=${value}"`);
      fs.mkdirSync(this.extras(home), { recursive: true });
      fs.writeFileSync(path.join(this.extras(home), "test.conf"), `[Service]\n${lines.join("\n")}\n`);
      return { user, home: home.data, agent: this.agent, packed: this.packed, port, unit, next: NEXT };
    },
    /** Runs a program of this computer to its end, as an app does: the one packed with it, or the installed one. */
    zerohead: async (body) => {
      const home = this.of(body);
      const program = String(body["program"]);
      assert([this.packed, home.user].some((folder) => program.startsWith(folder + path.sep)), `not a program of this computer: ${program}`);
      return this.exec(home, program, body["args"] as string[]);
    },
    /** A computer of somebody who has used zerohead since `version`, as the install command left it. */
    install_released: async (body) => {
      const home = this.of(body);
      const released = this.old.get(String(body["version"]));
      assert(released, `no released zerohead ${String(body["version"])}`);
      const program = path.join(home.user, ".local", "bin", "zerohead");
      fs.mkdirSync(path.dirname(program), { recursive: true });
      fs.copyFileSync(released, program);
      fs.chmodSync(program, 0o755);
      // A release looks for a newer one at zerohead.app by itself. This one gets its update from here.
      await this.well(home, program, "update", "--mode", "off");
      await this.well(home, program, "service", "install");
      await this.well(home, program, "harness", "connect", "claude_code", "--path", this.agent);
      return { program };
    },
    /**
     * **Update now**, after the download: the released program does its own part of it, which is all that
     * can still go wrong. It cannot be given another key to trust, so the new program is put where its
     * server puts one that it fetched and checked (`crates/server/src/update.rs`).
     */
    update: async (body) => {
      const home = this.of(body);
      const bin = path.join(home.user, ".local", "bin");
      fs.copyFileSync(path.join(this.packed, "zerohead"), path.join(bin, ".zerohead.new"));
      fs.chmodSync(path.join(bin, ".zerohead.new"), 0o755);
      fs.linkSync(path.join(bin, "zerohead"), path.join(bin, ".zerohead.previous"));
      const db = new DatabaseSync(path.join(home.data, "instance.sqlite"));
      try {
        db.exec("PRAGMA busy_timeout = 10000");
        const changed = db.prepare("UPDATE update_state SET phase = ? WHERE id = 1").run(`restarting: ${NEXT}`);
        assert(Number(changed.changes) === 1, "the released zerohead has no update state");
      } finally {
        db.close();
      }
      const said = await this.well(home, path.join(bin, ".zerohead.previous"), "update", "--finish", "--service", home.unit, "--to", NEXT, "--home", home.data, "--service-runtime");
      return { said };
    },
    /** The other way to update: the install command once more. */
    install_again: async (body) => {
      const home = this.of(body);
      const env = { ...home.env, ZEROHEAD_DOWNLOAD_URL: this.downloads };
      return { said: await this.well({ ...home, env }, "sh", path.join(repoRoot, "site", "public", "install.sh")) };
    },
    /** A call of a page that was paired with this computer, which is how everything asked before there was an access file. */
    old_call: async (body) => {
      const home = this.of(body);
      home.token ??= await this.pair(home);
      return { result: await this.call(home, home.token, String(body["method"]), body["params"] as Json) };
    },
    health: async (body) => ({ version: await this.health(this.of(body)) }),
    /** What the service manager knows of its service, and what is on the disk. */
    installed: async (body) => {
      const home = this.of(body);
      const files = (folder: string) => (fs.existsSync(folder) ? fs.readdirSync(folder).sort() : null);
      return {
        active: (await this.systemctl("show", "-p", "ActiveState", "--value", `${home.unit}.service`)).trim() === "active",
        pid: Number((await this.systemctl("show", "-p", "MainPID", "--value", `${home.unit}.service`)).trim()),
        unit: fs.existsSync(this.extras(home).replace(/\.d$/, "")),
        programs: files(path.join(home.user, ".local", "bin")) ?? [],
        data: files(home.data),
      };
    },
  };

  private async pair(home: Home): Promise<string> {
    const said = await this.well(home, path.join(home.user, ".local", "bin", "zerohead"), "pair");
    const code = /Pairing code: (\S+)/.exec(said)?.[1];
    assert(code, `no pairing code:\n${said}`);
    const answer = await fetch(`http://127.0.0.1:${home.port}/api/pair`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code, device_name: "The page of the old app" }),
    });
    const body = (await answer.json()) as Json;
    assert(answer.ok && typeof body["token"] === "string", `it was not paired: ${JSON.stringify(body)}`);
    return body["token"];
  }

  private call(home: Home, token: string, method: string, params: Json): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const socket = new WebSocket(`ws://127.0.0.1:${home.port}/ws`);
      const over = setTimeout(() => fail(new Error(`${method} was not answered`)), 60_000);
      const fail = (error: Error) => {
        clearTimeout(over);
        socket.terminate();
        reject(error);
      };
      socket.on("error", fail);
      socket.on("open", () => socket.send(JSON.stringify({ id: "login", method: "auth.login", params: { token } })));
      socket.on("message", (data) => {
        const said = JSON.parse(data.toString()) as { id?: string; ok?: boolean; result?: unknown; error?: unknown };
        if (said.id === undefined) return;
        if (!said.ok) return fail(new Error(`${said.id === "login" ? "auth.login" : method}: ${JSON.stringify(said.error)}`));
        if (said.id === "login") return socket.send(JSON.stringify({ id: "call", method, params }));
        clearTimeout(over);
        socket.close();
        resolve(said.result);
      });
    });
  }
}
