import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { openAppSignIn, APP_SIGN_INS_PER_COMPUTER } from "../src/app-sign-in/db.js";
import { base64UrlEncode, generateRandomToken, sha256Hex } from "../src/crypto/encoding.js";
import { openHook } from "../src/hooks/seal.js";
import { decodeRelayFrame, encodeRelayFrame, RelayFrameType } from "../src/relay/framing.js";
import { apiFetch, BASE_URL, connectTestWebSocket, signUpUser } from "./helpers.js";
import worker from "../src/index.js";

async function linkedComputer() {
  const owner = await signUpUser(`apps-${crypto.randomUUID()}@example.com`);
  const key = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, [
    "deriveBits",
  ])) as CryptoKeyPair;
  const raw = new Uint8Array(await crypto.subtle.exportKey("raw", key.publicKey));
  const res = await apiFetch("/v1/computers", {
    method: "POST",
    headers: { "Content-Type": "application/json", Cookie: owner.cookie },
    body: JSON.stringify({ name: "App Mac", public_key: base64UrlEncode(raw) }),
  });
  const { computer, credential } = (await res.json()) as { computer: { id: string }; credential: string };
  return { owner, key, computer, credential };
}

function open(credential: string, body: unknown) {
  return apiFetch("/v1/computers/me/app-sign-ins", {
    method: "POST",
    headers: { Authorization: `Bearer ${credential}`, "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

async function waiting(credential: string): Promise<string> {
  const state = generateRandomToken("", 32);
  expect((await open(credential, { state_hash: await sha256Hex(state) })).status).toBe(201);
  return state;
}

const back = (query: string, method = "GET") => apiFetch(`/app-sign-in/return?${query}`, { method });
const queued = (id: string) => env.COMPUTER_RELAY.getByName(id).queuedHooks();
const rows = async (id: string) =>
  (await env.DB.prepare(`SELECT COUNT(*) AS n FROM app_sign_ins WHERE computer_id = ?`).bind(id).first<{ n: number }>())!.n;

describe("Signing in to an app (PROTOCOL.md §14)", () => {
  it("says who zerohead is at the address that is its client ID", async () => {
    const res = await apiFetch("/app-sign-in/client.json");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toContain("application/json");
    const text = await res.text();
    // Apps read at most 5 KB of it.
    expect(text.length).toBeLessThan(5 * 1024);
    const doc = JSON.parse(text) as Record<string, unknown>;
    expect(doc["client_id"]).toBe(`${BASE_URL}/app-sign-in/client.json`);
    expect(doc["token_endpoint_auth_method"]).toBe("none");
    expect(doc["redirect_uris"]).toEqual([
      `${BASE_URL}/app-sign-in/return`,
      "http://127.0.0.1/api/app-sign-in/return",
      "http://127.0.0.1:4747/api/app-sign-in/return",
      "http://localhost/api/app-sign-in/return",
      "http://localhost:4747/api/app-sign-in/return",
      "http://[::1]/api/app-sign-in/return",
      "http://[::1]:4747/api/app-sign-in/return",
    ]);
  });

  it("seals the whole answer to the computer that asked, once, and shows a page that runs nothing", async () => {
    const { key, computer, credential } = await linkedComputer();
    const state = await waiting(credential);
    const socket = (
      await connectTestWebSocket("/v1/relay/computer", {
        Authorization: `Bearer ${credential}`,
        "X-Zerohead-Hooks": "1",
      })
    ).socket!;
    const query = `code=one-time%2Bcode&state=${state}&iss=${encodeURIComponent("https://app.example")}`;

    const res = await back(query);
    expect(res.status).toBe(200);
    const page = await res.text();
    expect(page).toContain("You can close this window");
    expect(page).not.toContain("one-time");
    expect(page).not.toContain("<script");
    expect(res.headers.get("cache-control")).toBe("no-store");
    expect(res.headers.get("referrer-policy")).toBe("no-referrer");
    expect(res.headers.get("content-security-policy")).toMatch(/^default-src 'none'; style-src 'sha256-/);

    const frame = decodeRelayFrame((await socket.nextMessage()) as Uint8Array);
    expect(frame.type).toBe(RelayFrameType.HOOK);
    const opened = await openHook(key, computer.id, frame.payload);
    expect(opened.headers.kind).toBe("app_sign_in");
    expect(new TextDecoder().decode(opened.body)).toBe(query);
    socket.ws.send(encodeRelayFrame(RelayFrameType.HOOK_ACK, frame.connId));

    // The same answer again: nothing goes to the computer.
    const again = await back(query);
    expect(again.status).toBe(400);
    expect(await again.text()).toContain("This page is no longer open");
    expect(await rows(computer.id)).toBe(0);
    socket.close();
  });

  it("keeps the answer for a computer that is away, and says so", async () => {
    const { computer, credential } = await linkedComputer();
    const state = await waiting(credential);
    const res = await back(`error=access_denied&state=${state}`);
    expect(res.status).toBe(200);
    expect(await res.text()).toContain("Your computer is not connected");
    expect(await queued(computer.id)).toBe(1);
  });

  it("answers an unknown, malformed or late state the same way, and a HEAD uses nothing up", async () => {
    const { computer, credential } = await linkedComputer();
    for (const query of ["", "state=short&code=x", `state=${generateRandomToken("", 32)}&code=x`]) {
      const res = await back(query);
      expect(res.status).toBe(400);
      expect(await res.text()).toContain("This page is no longer open");
    }
    const late = generateRandomToken("", 32);
    await openAppSignIn(env.DB, computer.id, await sha256Hex(late), Date.now() - 10 * 60 * 1000 - 1);
    expect((await back(`state=${late}&code=x`)).status).toBe(400);

    const state = await waiting(credential);
    expect((await back(`state=${state}&code=x`, "HEAD")).status).toBe(405);
    expect((await back(`state=${state}&code=${"x".repeat(9000)}`)).status).toBe(400);
    expect(await queued(computer.id)).toBe(0);
    expect((await back(`state=${state}&code=x`)).status).toBe(200);
  });

  it("opens one only for a computer, with a hash and never the state, and keeps at most twenty", async () => {
    const { owner, computer, credential } = await linkedComputer();
    expect((await open("zhc_wrong", { state_hash: "0".repeat(64) })).status).toBe(401);
    const asOwner = await apiFetch("/v1/computers/me/app-sign-ins", {
      method: "POST",
      headers: { Cookie: owner.cookie, "Content-Type": "application/json" },
      body: "{}",
    });
    expect(asOwner.status).toBe(401);
    expect((await open(credential, { state_hash: generateRandomToken("", 32) })).status).toBe(400);

    const first = await waiting(credential);
    for (let i = 0; i < APP_SIGN_INS_PER_COMPUTER; i++) await waiting(credential);
    expect(await rows(computer.id)).toBe(APP_SIGN_INS_PER_COMPUTER);
    expect((await back(`state=${first}&code=x`)).status).toBe(400);

    const removed = await apiFetch("/v1/computers/me", {
      method: "DELETE",
      headers: { Authorization: `Bearer ${credential}` },
    });
    expect(removed.status).toBe(200);
    expect(await rows(computer.id)).toBe(0);
  });
});

describe("Signing in to an app: what was abandoned", () => {
  it("goes with the scheduled job, and one that still waits stays", async () => {
    const { computer, credential } = await linkedComputer();
    const old = await sha256Hex(generateRandomToken("", 32));
    await env.DB.prepare(`INSERT INTO app_sign_ins (state_hash, computer_id, expires_at) VALUES (?, ?, ?)`)
      .bind(old, computer.id, Date.now() - 1)
      .run();
    const state = await waiting(credential);
    await env.DB.prepare(`INSERT OR IGNORE INTO app_sign_ins (state_hash, computer_id, expires_at) VALUES (?, ?, ?)`)
      .bind(old, computer.id, Date.now() - 1)
      .run();
    const work: Promise<unknown>[] = [];
    const ctx = { waitUntil: (p: Promise<unknown>) => void work.push(p), passThroughOnException: () => undefined };
    worker.scheduled({} as ScheduledController, env as never, ctx as unknown as ExecutionContext);
    await Promise.all(work);
    const kept = await env.DB.prepare(`SELECT state_hash FROM app_sign_ins WHERE computer_id = ?`).bind(computer.id).all();
    expect(kept.results).toEqual([{ state_hash: await sha256Hex(state) }]);
  });
});
