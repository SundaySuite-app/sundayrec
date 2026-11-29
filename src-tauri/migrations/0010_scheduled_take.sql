-- B4 — the log of scheduled takes (planlegger-tillit fase B).
--
-- One row per scheduled take with how it ended: started / retried / fallback
-- mic / silent / failed / missed (with the reason in `detail`) / test. The
-- health sheet shows the newest twenty; the store layer trims the rest.
--
-- A NEW table rather than `wake_failure` (0004): that one has a CHECK on its
-- `kind` ('missed' | 'test_ok' | 'test_fail') that cannot be widened without
-- rebuilding the table, and a log of takes is not a log of wakes. Add-only, per
-- the rule in `db/store.rs`. Timestamps are unix ms (REAL), like the other tables.
create table if not exists scheduled_take (
  id           TEXT PRIMARY KEY,
  ts           REAL NOT NULL,           -- unix ms when the line was written
  scheduled_at TEXT NOT NULL,           -- local ISO the take was due
  outcome      TEXT NOT NULL,           -- TakeOutcome tag (snake_case)
  detail       TEXT                     -- 'app_closed' | 'asleep' | error text | NULL
);

create index if not exists idx_scheduled_take_ts on scheduled_take (ts DESC);
