-- An invite needs its password as well as its code: the link alone lets nobody
-- in. Only a SHA-256 of the password is kept (it is generated with more than
-- 110 bits of entropy, so a slow hash would add nothing).
--
-- Invites from before this have no password and stop working.
ALTER TABLE invites ADD COLUMN secret_hash BYTEA;

-- Voice channels are always end-to-end encrypted, like DMs and group calls.
UPDATE channels SET e2ee = TRUE WHERE kind = 'voice';
