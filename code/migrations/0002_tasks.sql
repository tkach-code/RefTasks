-- Tasks. The id is the task's permanent number, shown as #id.

CREATE TABLE task (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,  -- AUTOINCREMENT: numbers are never reused
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    priority    TEXT NOT NULL DEFAULT 'low' CHECK (priority IN ('low', 'medium', 'high')),
    status      TEXT NOT NULL DEFAULT 'new'
                CHECK (status IN ('new', 'pending', 'in_progress', 'complete')),
    due_date    TEXT,                               -- YYYY-MM-DD, a calendar day, or NULL
    creator_id  INTEGER NOT NULL REFERENCES member(id),
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX task_creator_id ON task(creator_id);
