
ALTER TABLE artifact ADD COLUMN share_token TEXT;

CREATE UNIQUE INDEX artifact_share_token ON artifact(share_token);
