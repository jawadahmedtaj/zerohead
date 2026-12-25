/** Sign-ins that wait for the browser to come back, in D1 (migration 0008, PROTOCOL.md §14.2). */

/** How long one waits, as on the computer. */
export const APP_SIGN_IN_TTL_MS = 10 * 60 * 1000;
/** Most that wait for one computer. A new one past this ends the oldest. */
export const APP_SIGN_INS_PER_COMPUTER = 20;

/** `stateHash` is the SHA-256 (hex) of the state the computer keeps. */
export async function openAppSignIn(
  db: D1Database,
  computerId: string,
  stateHash: string,
  now: number,
): Promise<number> {
  const expiresAt = now + APP_SIGN_IN_TTL_MS;
  await db.batch([
    db.prepare(`DELETE FROM app_sign_ins WHERE expires_at <= ?`).bind(now),
    db
      .prepare(`INSERT INTO app_sign_ins (state_hash, computer_id, expires_at) VALUES (?, ?, ?)`)
      .bind(stateHash, computerId, expiresAt),
    db
      .prepare(
        `DELETE FROM app_sign_ins WHERE computer_id = ?1 AND state_hash NOT IN (
           SELECT state_hash FROM app_sign_ins WHERE computer_id = ?1
           ORDER BY expires_at DESC, rowid DESC LIMIT ?2)`,
      )
      .bind(computerId, APP_SIGN_INS_PER_COMPUTER),
  ]);
  return expiresAt;
}

/** Every sign-in whose time is up, whoever's it was. */
export async function dropOldAppSignIns(db: D1Database, now: number): Promise<void> {
  await db.prepare(`DELETE FROM app_sign_ins WHERE expires_at <= ?`).bind(now).run();
}

/** Uses a waiting sign-in up, in one statement, and answers whose it was. */
export async function takeAppSignIn(
  db: D1Database,
  stateHash: string,
  now: number,
): Promise<{ computer_id: string; public_key: string } | null> {
  const taken = await db
    .prepare(`DELETE FROM app_sign_ins WHERE state_hash = ? AND expires_at > ? RETURNING computer_id`)
    .bind(stateHash, now)
    .first<{ computer_id: string }>();
  if (!taken) return null;
  const computer = await db
    .prepare(`SELECT public_key FROM computers WHERE id = ?`)
    .bind(taken.computer_id)
    .first<{ public_key: string }>();
  return computer ? { computer_id: taken.computer_id, public_key: computer.public_key } : null;
}
