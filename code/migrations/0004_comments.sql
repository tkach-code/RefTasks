-- Comments on tasks. Deleted with their task.

CREATE TABLE comment (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id    INTEGER NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    author_id  INTEGER NOT NULL REFERENCES member(id),
    body       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX comment_task_id ON comment(task_id, created_at);
