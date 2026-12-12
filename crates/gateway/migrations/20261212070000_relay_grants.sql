-- Retain the generation on revocation. A delayed acknowledgment from an
-- earlier enrollment must not resurrect a revoked peer.
ALTER TABLE paired_devices ADD COLUMN relay_generation INTEGER NOT NULL DEFAULT 0;

-- The row is the live grant. Credential and device revocation share the
-- same transaction, including callers such as auth reset outside the daemon.
CREATE TABLE IF NOT EXISTS relay_grants (
    device_id TEXT PRIMARY KEY NOT NULL REFERENCES paired_devices(device_id),
    api_key_id INTEGER NOT NULL UNIQUE REFERENCES api_keys(id),
    token_hash TEXT NOT NULL UNIQUE REFERENCES device_tokens(token_hash),
    host_fingerprint BLOB NOT NULL CHECK(length(host_fingerprint) = 32),
    peer_key BLOB NOT NULL UNIQUE CHECK(length(peer_key) = 32),
    dial_key BLOB NOT NULL UNIQUE CHECK(length(dial_key) = 33)
);

CREATE TRIGGER IF NOT EXISTS relay_revoke_credentials AFTER DELETE ON relay_grants
BEGIN
    UPDATE api_keys SET revoked_at = datetime('now')
        WHERE id = OLD.api_key_id AND revoked_at IS NULL;
    UPDATE device_tokens SET revoked = 1 WHERE device_id = OLD.device_id AND revoked = 0;
    UPDATE paired_devices SET status = 'revoked', revoked_at = datetime('now')
        WHERE device_id = OLD.device_id AND status = 'active';
END;

CREATE TRIGGER IF NOT EXISTS relay_revoke_api_key AFTER UPDATE OF revoked_at ON api_keys
WHEN NEW.revoked_at IS NOT NULL
BEGIN
    DELETE FROM relay_grants WHERE api_key_id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS relay_delete_api_key AFTER DELETE ON api_keys
BEGIN
    DELETE FROM relay_grants WHERE api_key_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS relay_revoke_device AFTER UPDATE OF status ON paired_devices
WHEN NEW.status = 'revoked'
BEGIN
    DELETE FROM relay_grants WHERE device_id = NEW.device_id;
END;

-- Never let ordinary node approval, Ed25519 migration or rotation add a
-- second authentication path to an enrolled relay peer.
CREATE TRIGGER IF NOT EXISTS relay_protect_peer BEFORE UPDATE OF public_key ON paired_devices
WHEN OLD.relay_generation > 0
BEGIN
    SELECT RAISE(ABORT, 'relay peer requires fresh enrollment');
END;

CREATE TRIGGER IF NOT EXISTS relay_protect_token BEFORE INSERT ON device_tokens
WHEN EXISTS (SELECT 1 FROM relay_grants WHERE device_id = NEW.device_id)
BEGIN
    SELECT RAISE(ABORT, 'relay peer requires fresh enrollment');
END;
