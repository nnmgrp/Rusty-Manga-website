-- Этап 4: форум (категории, темы, ответы с вложениями и feature-флаги сайта).
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('forum_enabled', '1');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('teams_enabled', '0');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('allow_user_team_creation', '0');

CREATE TABLE IF NOT EXISTS forum_categories (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    slug        TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    sort_order  INTEGER NOT NULL DEFAULT 0,
    locked      INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

INSERT OR IGNORE INTO forum_categories (slug, name, description, sort_order, locked)
VALUES ('general', 'Общее', 'Обсуждение манги, сайта и свободные темы', 0, 0);

CREATE TABLE IF NOT EXISTS forum_topics (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    category_id INTEGER NOT NULL REFERENCES forum_categories(id) ON DELETE RESTRICT,
    author_id   INTEGER REFERENCES users(id) ON DELETE SET NULL,
    title       TEXT NOT NULL,
    body        TEXT NOT NULL DEFAULT '',
    image_path  TEXT NOT NULL DEFAULT '',
    pinned      INTEGER NOT NULL DEFAULT 0,
    locked      INTEGER NOT NULL DEFAULT 0,
    deleted     INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX IF NOT EXISTS idx_forum_topics_list
    ON forum_topics(deleted, pinned DESC, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_forum_topics_category
    ON forum_topics(category_id, deleted, pinned DESC, created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS forum_posts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    topic_id    INTEGER NOT NULL REFERENCES forum_topics(id) ON DELETE CASCADE,
    parent_id   INTEGER REFERENCES forum_posts(id) ON DELETE SET NULL,
    author_id   INTEGER REFERENCES users(id) ON DELETE SET NULL,
    body        TEXT NOT NULL,
    image_path  TEXT NOT NULL DEFAULT '',
    deleted     INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX IF NOT EXISTS idx_forum_posts_topic
    ON forum_posts(topic_id, created_at ASC, id ASC);
