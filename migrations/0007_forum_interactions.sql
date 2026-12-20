-- Этап 4 (доработка по макетам): просмотры, лайки и закладки тем форума.
ALTER TABLE forum_topics ADD COLUMN views INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS forum_likes (
    topic_id   INTEGER NOT NULL REFERENCES forum_topics(id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (topic_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_forum_likes_user ON forum_likes(user_id);

CREATE TABLE IF NOT EXISTS forum_bookmarks (
    topic_id   INTEGER NOT NULL REFERENCES forum_topics(id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (topic_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_forum_bookmarks_user ON forum_bookmarks(user_id, created_at DESC);
