CREATE TABLE artifact (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id    INTEGER NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('document', 'drawing')),
    name       TEXT NOT NULL,
    content    BLOB NOT NULL,
    created_by INTEGER NOT NULL REFERENCES member(id),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    changed_by INTEGER NOT NULL REFERENCES member(id),
    changed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX artifact_task_id ON artifact(task_id, created_at, id);
