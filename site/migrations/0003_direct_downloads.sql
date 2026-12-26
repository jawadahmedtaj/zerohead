-- Adds the kind 'direct' (a person's browser), and corrects what was counted as an install before
-- the installers said who they were. Checked against Cloudflare's request analytics, 14 to 26 December.
CREATE TABLE download_daily_new (
  day TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('install', 'update', 'direct')),
  version TEXT NOT NULL,
  platform TEXT NOT NULL,
  country TEXT NOT NULL,
  count INTEGER NOT NULL DEFAULT 0 CHECK (count >= 0),
  PRIMARY KEY (day, kind, version, platform, country)
);
INSERT INTO download_daily_new (day, kind, version, platform, country, count)
  SELECT day, kind, version, platform, country, count FROM download_daily;
DROP TABLE download_daily;
ALTER TABLE download_daily_new RENAME TO download_daily;

CREATE INDEX IF NOT EXISTS idx_download_daily_day ON download_daily (day);
CREATE INDEX IF NOT EXISTS idx_download_daily_country ON download_daily (country);
CREATE INDEX IF NOT EXISTS idx_download_daily_platform ON download_daily (platform);
CREATE INDEX IF NOT EXISTS idx_download_daily_version ON download_daily (version);

-- Our own release checks (curl and python-requests, one of each platform) and link crawlers
-- (facebookexternalhit, ChatGPT-User). One each, so a real install counted since then stays.
UPDATE download_daily SET count = count - 1
WHERE kind = 'install' AND count > 0 AND (
  (day = '2026-12-26' AND country = 'MY' AND version IN ('0.32.0', '0.33.0', '0.33.1'))
  OR (day = '2026-12-23' AND country = 'MY' AND version = '0.29.0')
  OR (day = '2026-12-24' AND country = 'US' AND version IN ('0.26.0', '0.30.0'))
  OR (day = '2026-12-20' AND country = 'US' AND version = '0.23.0' AND platform = 'macos-aarch64')
);
DELETE FROM download_daily WHERE count = 0;

-- Three downloads with a browser.
UPDATE download_daily SET kind = 'direct'
WHERE kind = 'install' AND day = '2026-12-24' AND version = '0.30.0' AND country IN ('DE', 'CA');
