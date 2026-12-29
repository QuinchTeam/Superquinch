-- A NULL response reserves an attempt before any external effect.
-- The single-owner runtime must reconcile it before accepting another command.
CREATE UNIQUE INDEX one_pending_receipt ON receipts ((1)) WHERE response IS NULL;

CREATE TRIGGER resolve_only_once BEFORE UPDATE ON receipts
WHEN OLD.response IS NOT NULL OR NEW.response IS NULL
    OR OLD.request_key <> NEW.request_key OR OLD.fingerprint <> NEW.fingerprint
BEGIN
    SELECT RAISE(ABORT, 'only a pending receipt can be resolved');
END;
