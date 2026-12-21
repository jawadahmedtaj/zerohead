//! Install-level managed browser runtime configuration (`instance.sqlite`, `plan/49`).

use rusqlite::{OptionalExtension, params};
use zerohead_core::{
    BrowserConfig, MAX_BROWSER_IDLE_SHUTDOWN_SECS, MAX_BROWSER_MAX_CONCURRENT_PAGES,
    MIN_BROWSER_IDLE_SHUTDOWN_SECS, MIN_BROWSER_MAX_CONCURRENT_PAGES, now_ms,
};

use crate::{Result, Store, StoreError};

impl Store {
    /// Returns the install-level managed browser configuration, or defaults when no row has been
    /// saved yet.
    pub fn get_browser_config(&self) -> Result<BrowserConfig> {
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT binary_path, max_concurrent_pages, idle_shutdown_secs, updated_at
                 FROM browser_config WHERE id = 1",
                [],
                |row| {
                    Ok(BrowserConfig {
                        binary_path: row.get(0)?,
                        max_concurrent_pages: row.get(1)?,
                        idle_shutdown_secs: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    /// Upserts the singleton `browser_config` row (`id = 1`). Local-only mutation.
    pub fn set_browser_config(&self, config: &BrowserConfig) -> Result<BrowserConfig> {
        self.writable()?;
        if !(MIN_BROWSER_MAX_CONCURRENT_PAGES..=MAX_BROWSER_MAX_CONCURRENT_PAGES)
            .contains(&config.max_concurrent_pages)
        {
            return Err(StoreError::Invalid(format!(
                "max_concurrent_pages must be between {MIN_BROWSER_MAX_CONCURRENT_PAGES} and {MAX_BROWSER_MAX_CONCURRENT_PAGES}"
            )));
        }
        if !(MIN_BROWSER_IDLE_SHUTDOWN_SECS..=MAX_BROWSER_IDLE_SHUTDOWN_SECS)
            .contains(&config.idle_shutdown_secs)
        {
            return Err(StoreError::Invalid(format!(
                "idle_shutdown_secs must be between {MIN_BROWSER_IDLE_SHUTDOWN_SECS} and {MAX_BROWSER_IDLE_SHUTDOWN_SECS}"
            )));
        }
        let binary_path = config
            .binary_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        self.conn().execute(
            "INSERT INTO browser_config (
                 id, binary_path, max_concurrent_pages, idle_shutdown_secs, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET
                 binary_path = excluded.binary_path,
                 max_concurrent_pages = excluded.max_concurrent_pages,
                 idle_shutdown_secs = excluded.idle_shutdown_secs,
                 updated_at = excluded.updated_at",
            params![
                binary_path,
                config.max_concurrent_pages,
                config.idle_shutdown_secs,
                now_ms(),
            ],
        )?;
        self.get_browser_config()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use zerohead_core::{DEFAULT_BROWSER_IDLE_SHUTDOWN_SECS, DEFAULT_BROWSER_MAX_CONCURRENT_PAGES};

    #[test]
    fn browser_config_defaults_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();

        let initial = store.get_browser_config().unwrap();
        assert_eq!(initial.binary_path, None);
        assert_eq!(
            initial.max_concurrent_pages,
            DEFAULT_BROWSER_MAX_CONCURRENT_PAGES
        );
        assert_eq!(
            initial.idle_shutdown_secs,
            DEFAULT_BROWSER_IDLE_SHUTDOWN_SECS
        );
        assert_eq!(initial.updated_at, 0);

        let saved = store
            .set_browser_config(&BrowserConfig {
                binary_path: Some("  /usr/bin/chromium  ".into()),
                max_concurrent_pages: 8,
                idle_shutdown_secs: 900,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(saved.binary_path.as_deref(), Some("/usr/bin/chromium"));
        assert_eq!(saved.max_concurrent_pages, 8);
        assert_eq!(saved.idle_shutdown_secs, 900);
        assert!(saved.updated_at > 0);

        // Blank binary path normalizes back to None.
        let cleared = store
            .set_browser_config(&BrowserConfig {
                binary_path: Some("   ".into()),
                max_concurrent_pages: 4,
                idle_shutdown_secs: 600,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(cleared.binary_path, None);
    }

    #[test]
    fn browser_config_validates_bounds_and_rejects_read_only_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();

        assert!(matches!(
            store.set_browser_config(&BrowserConfig {
                max_concurrent_pages: 0,
                ..Default::default()
            }),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.set_browser_config(&BrowserConfig {
                max_concurrent_pages: 33,
                ..Default::default()
            }),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.set_browser_config(&BrowserConfig {
                idle_shutdown_secs: 29,
                ..Default::default()
            }),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.set_browser_config(&BrowserConfig {
                idle_shutdown_secs: 86_401,
                ..Default::default()
            }),
            Err(StoreError::Invalid(_))
        ));
        drop(store);

        let ro = Store::open_read_only(dir.path()).unwrap();
        assert!(ro.get_browser_config().is_ok());
        assert!(matches!(
            ro.set_browser_config(&BrowserConfig::default()),
            Err(StoreError::Conflict(_))
        ));
    }

    #[test]
    fn upgrading_instance_db_to_0024_adds_browser_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("instance.sqlite");
        // Apply all instance migrations prior to 0024.
        let pre_migrations = &crate::instance::MIGRATIONS[..crate::instance::MIGRATIONS.len() - 1];
        drop(db::open(&path, pre_migrations).unwrap());

        let store = Store::open(dir.path()).unwrap();
        let cfg = store.get_browser_config().unwrap();
        assert_eq!(
            cfg.max_concurrent_pages,
            DEFAULT_BROWSER_MAX_CONCURRENT_PAGES
        );
        let saved = store
            .set_browser_config(&BrowserConfig {
                binary_path: Some("/opt/chrome".into()),
                max_concurrent_pages: 6,
                idle_shutdown_secs: 300,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(saved.binary_path.as_deref(), Some("/opt/chrome"));
    }
}
