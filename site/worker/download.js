// The website's only Worker code. It answers:
//   - https://zerohead.app/download/<key> from the R2 bucket zerohead-downloads (the DOWNLOADS
//     binding in wrangler.jsonc), where the release workflow puts zerohead's releases
//     (.github/workflows/release.yml):
//       releases/<version>/<file>   never changes, cached for a year
//       latest/<platform>           names the latest release, cached for 5 minutes (linux-x86_64,
//                                   macos-aarch64, windows-x86_64; the archive is a .zip on Windows)
//   - https://zerohead.app/api/downloads: the total number of downloads, public.
//   - https://zerohead.app/api/stats: the daily counts by version, platform and country, for the
//     owner. Cloudflare Access asks for a sign-in on /stats and /api/stats, and this Worker checks
//     Access's signed token again, so nothing is answered without it.
// Both read the D1 database zerohead-site-stats (STATS_DB), which has no IPs, user IDs or cookies.
//
// Only these addresses are routed to this Worker (assets.run_worker_first in wrangler.jsonc);
// anything else that reaches it is passed to the static files.
// Only GET and HEAD; a single range is honoured on /download/*.

const YEAR = 'public, max-age=31536000, immutable'
const SHORT = 'public, max-age=300'
const ARCHIVE_KEY = /^releases\/([^/]+)\/zerohead-\1-([a-z0-9_-]+)\.(?:tar\.gz|zip)$/

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url)
    if (url.pathname === '/api/downloads') return handleTotal(request, env)
    if (url.pathname === '/api/stats') return handleStats(request, env)
    if (!url.pathname.startsWith('/download/')) return env.ASSETS.fetch(request)
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return text(405, 'Only GET and HEAD.\n', { allow: 'GET, HEAD' })
    }
    let key
    try {
      key = decodeURIComponent(url.pathname.slice('/download/'.length))
    } catch {
      return notFound()
    }
    if (!key || key.split('/').some(part => part === '' || part === '.' || part === '..')) return notFound()

    const ranged = request.method === 'GET' && request.headers.has('range')
    let object
    try {
      object = request.method === 'HEAD'
        ? await env.DOWNLOADS.head(key)
        : await env.DOWNLOADS.get(key, ranged ? { range: request.headers } : {})
    } catch {
      // A range R2 refuses; any other failure of the bucket is not the visitor's.
      if (ranged) return text(416, 'That range is not in the file.\n')
      return text(502, 'The downloads cannot be read right now. Try again later.\n')
    }
    if (!object) return notFound()

    const headers = new Headers({
      'content-type': contentType(key),
      'cache-control': key.startsWith('latest/') ? SHORT : YEAR,
      'accept-ranges': 'bytes',
      'x-content-type-options': 'nosniff',
      etag: object.httpEtag,
      'last-modified': object.uploaded.toUTCString()
    })
    let status = 200
    let length = object.size
    // R2 answers a range it cannot use (two ranges, past the end, another unit) with the whole
    // file: that is a plain 200.
    const [start, count] = ranged && object.range ? span(object.range, object.size) : [0, object.size]
    if (start !== 0 || count !== object.size) {
      status = 206
      length = count
      headers.set('content-range', `bytes ${start}-${start + count - 1}/${object.size}`)
    }
    headers.set('content-length', String(length))

    // Count full binary downloads (or a ranged request starting at byte 0), ignoring HEAD,
    // checksums, signatures, update checks, mid-file resume chunks, and everything that is not
    // an installer, zerohead's updater or a person's browser (classifyKind).
    if (
      env.STATS_DB &&
      request.method === 'GET' &&
      (status === 200 || (status === 206 && start === 0)) &&
      !request.headers.has('x-zerohead-check')
    ) {
      const parsed = parseArchiveKey(key)
      const kind = classifyKind(request.headers.get('user-agent'))
      if (parsed && kind) {
        const entry = {
          day: new Date().toISOString().slice(0, 10),
          kind,
          version: parsed.version,
          platform: parsed.platform,
          country: normalizeCountry(request.cf?.country)
        }
        const write = recordDownload(env.STATS_DB, entry).catch(() => {})
        if (ctx && typeof ctx.waitUntil === 'function') ctx.waitUntil(write)
      }
    }

    return new Response(request.method === 'HEAD' ? null : object.body, { status, headers })
  }
}

export function parseArchiveKey(key) {
  const m = ARCHIVE_KEY.exec(key)
  if (!m) return null
  return { version: m[1], platform: m[2] }
}

// install.sh and install.ps1 send "zerohead-install", the updater "zerohead". A plain curl or
// script is a release check or a crawler, so it counts as nothing.
export function classifyKind(userAgent) {
  const agent = (userAgent || '').toLowerCase()
  if (agent.startsWith('zerohead-install')) return 'install'
  if (/^zerohead(?:\/|$)/.test(agent)) return 'update'
  if (agent.startsWith('mozilla/') && !/bot|crawl|spider|chatgpt|externalhit|preview|headless|powershell/.test(agent)) return 'direct'
  return null
}

function normalizeCountry(raw) {
  if (typeof raw !== 'string') return 'XX'
  const code = raw.trim().toUpperCase()
  return /^[A-Z]{2}$/.test(code) ? code : 'XX'
}

async function recordDownload(db, { day, kind, version, platform, country }) {
  await db
    .prepare(
      `INSERT INTO download_daily (day, kind, version, platform, country, count)
       VALUES (?1, ?2, ?3, ?4, ?5, 1)
       ON CONFLICT (day, kind, version, platform, country)
       DO UPDATE SET count = count + 1`
    )
    .bind(day, kind, version, platform, country)
    .run()
}

async function handleTotal(request, env) {
  const headOnly = request.method === 'HEAD'
  if (request.method !== 'GET' && !headOnly) return text(405, 'Only GET and HEAD.\n', { allow: 'GET, HEAD' })
  try {
    const row = await env.STATS_DB.prepare('SELECT COALESCE(SUM(count), 0) AS total FROM download_daily').first()
    return jsonResponse({ total: Number(row?.total) || 0 }, headOnly, SHORT)
  } catch {
    // An unmigrated local database or a passing fault of D1: the site shows no number.
    return jsonResponse({ total: 0 }, headOnly, 'no-store')
  }
}

async function handleStats(request, env) {
  const headOnly = request.method === 'HEAD'
  if (request.method !== 'GET' && !headOnly) return text(405, 'Only GET and HEAD.\n', { allow: 'GET, HEAD' })
  if (!await signedIn(request, env)) return text(403, 'Sign in to see this.\n')
  try {
    const { results } = await env.STATS_DB.prepare(
      'SELECT day, kind, version, platform, country, count FROM download_daily ORDER BY day'
    ).all()
    return jsonResponse({ rows: results }, headOnly, 'private, no-store')
  } catch {
    return text(502, 'The counts cannot be read right now. Try again later.\n')
  }
}

let accessKeys = []

// Whether Cloudflare Access signed this request in: its token, for this application, still valid.
// Any fault is a no.
async function signedIn(request, env) {
  try {
    if (!env.ACCESS_TEAM || !env.ACCESS_AUD) return false
    const [head, body, signature, extra] = (request.headers.get('cf-access-jwt-assertion') ?? '').split('.')
    if (!signature || extra !== undefined) return false
    const { alg, kid } = JSON.parse(new TextDecoder().decode(base64url(head)))
    if (alg !== 'RS256' || !kid) return false
    let jwk = accessKeys.find(key => key.kid === kid)
    if (!jwk) {
      const response = await fetch(`${env.ACCESS_TEAM}/cdn-cgi/access/certs`)
      if (!response.ok) return false
      accessKeys = (await response.json()).keys
      jwk = accessKeys.find(key => key.kid === kid)
      if (!jwk) return false
    }
    const algorithm = { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }
    const key = await crypto.subtle.importKey('jwk', { kty: jwk.kty, n: jwk.n, e: jwk.e }, algorithm, false, ['verify'])
    if (!await crypto.subtle.verify(algorithm.name, key, base64url(signature), new TextEncoder().encode(`${head}.${body}`))) return false
    const claims = JSON.parse(new TextDecoder().decode(base64url(body)))
    const now = Date.now() / 1000
    return claims.iss === env.ACCESS_TEAM && [claims.aud].flat().includes(env.ACCESS_AUD) &&
      claims.exp > now && !(claims.nbf > now + 60)
  } catch {
    return false
  }
}

function base64url(value) {
  return Uint8Array.from(atob(value.replace(/-/g, '+').replace(/_/g, '/')), char => char.charCodeAt(0))
}

function jsonResponse(payload, headOnly, cacheControl) {
  const body = JSON.stringify(payload)
  return new Response(headOnly ? null : body, {
    status: 200,
    headers: {
      'content-type': 'application/json; charset=utf-8',
      'cache-control': cacheControl,
      'x-content-type-options': 'nosniff'
    }
  })
}

// The first byte and the number of bytes of an R2 range.
function span(range, size) {
  if ('suffix' in range && range.suffix !== undefined) {
    const count = Math.min(range.suffix, size)
    return [size - count, count]
  }
  const start = range.offset ?? 0
  return [start, range.length ?? size - start]
}

function contentType(key) {
  if (key.endsWith('.tar.gz')) return 'application/gzip'
  if (key.endsWith('.zip')) return 'application/zip'
  if (key.endsWith('.json')) return 'application/json; charset=utf-8'
  if (key.endsWith('.sha256') || key.endsWith('.signed') || key.startsWith('latest/')) return 'text/plain; charset=utf-8'
  return 'application/octet-stream'
}

function notFound() {
  return text(404, 'There is no download here.\n')
}

function text(status, body, extra = {}) {
  return new Response(body, {
    status,
    headers: { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store', ...extra }
  })
}
