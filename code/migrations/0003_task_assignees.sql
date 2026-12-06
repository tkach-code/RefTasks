-- Members assigned to a task (any number, including none).

CREATE TABLE task_assignee (
    task_id   INTEGER NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    member_id INTEGER NOT NULL REFERENCES member(id),
    PRIMARY KEY (task_id, member_id)
);

CREATE INDEX task_assignee_member_id ON task_assignee(member_id);
