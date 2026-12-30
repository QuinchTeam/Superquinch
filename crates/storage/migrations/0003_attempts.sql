-- One independent command key per in-flight attempt. Keep the transition
-- trigger from v2 and cap open reservations even if an owner misbehaves.
DROP INDEX one_pending_receipt;
CREATE INDEX pending_receipts ON receipts(request_key) WHERE response IS NULL;
CREATE TRIGGER bound_pending BEFORE INSERT ON receipts
WHEN NEW.response IS NULL AND (SELECT count(*) FROM receipts WHERE response IS NULL) >= 8
BEGIN
    SELECT RAISE(ABORT, 'too many reserved attempts');
END;
