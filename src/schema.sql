-- Relay's database. Agents, peers and identities are short lists that the
-- daemon also keeps in memory. Messages are only ever read from here.
CREATE TABLE settings (
  key   TEXT PRIMARY KEY,               -- host, identity
  value TEXT NOT NULL
) STRICT;

CREATE TABLE peers (
  host   TEXT PRIMARY KEY,
  key    TEXT NOT NULL,
  node   TEXT,
  ssh    TEXT,
  pinned TEXT
) STRICT;

CREATE TABLE agents (
  name     TEXT PRIMARY KEY,
  session  TEXT NOT NULL UNIQUE,
  provider TEXT NOT NULL,
  adapter  TEXT NOT NULL,
  state    TEXT NOT NULL,
  binding  TEXT NOT NULL                -- in the adapter's own format
) STRICT;

CREATE TABLE identities (
  id             TEXT PRIMARY KEY,
  name           TEXT NOT NULL,
  adapter        TEXT,
  retired        INTEGER,               -- NULL while registered
  removal_reason TEXT,
  conversation   TEXT
) STRICT;

-- The key keeps a session, and so its history, with a single identity.
CREATE TABLE identity_sessions (
  session  TEXT PRIMARY KEY,
  identity TEXT NOT NULL
) STRICT;

CREATE TABLE messages (
  seq               INTEGER PRIMARY KEY, -- order of arrival
  status            TEXT NOT NULL,
  fetched           INTEGER NOT NULL,
  alert             INTEGER,             -- when to report a failure
  original_sessions TEXT,                -- JSON pair, for a recovered answer
  -- SQLite takes these from the message, so that queries can use them.
  id                TEXT NOT NULL AS (json_extract(message, '$.id')) STORED,
  created           INTEGER NOT NULL AS (json_extract(message, '$.created')) STORED,
  sender            TEXT NOT NULL AS (json_extract(message, '$.from')) STORED,
  sender_session    TEXT NOT NULL AS (json_extract(message, '$.src')) STORED,
  recipient         TEXT NOT NULL AS (json_extract(message, '$.to')) STORED,
  recipient_session TEXT NOT NULL AS (json_extract(message, '$.dst')) STORED,
  reply_to          TEXT AS (json_extract(message, '$.reply_to')) STORED,
  sender_host       TEXT AS (substr(sender, instr(sender, '@') + 1)) VIRTUAL,
  recipient_host    TEXT AS (substr(recipient, instr(recipient, '@') + 1)) VIRTUAL,
  message           TEXT NOT NULL        -- JSON, never changes
) STRICT;

-- For what the daemon asks several times a second, even when nothing happens.
CREATE INDEX messages_id ON messages (id);
CREATE INDEX messages_status ON messages (status);
CREATE INDEX messages_alert ON messages (fetched, alert) WHERE alert IS NOT NULL;
CREATE INDEX messages_reply_to ON messages (reply_to) WHERE reply_to IS NOT NULL;
