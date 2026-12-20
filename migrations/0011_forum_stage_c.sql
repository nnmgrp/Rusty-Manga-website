-- Этап В: настройки загрузок форума (лимит фото, GIF в комментариях), пользовательские категории и трекинг загрузок.
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('forum_max_images', '5');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('allow_forum_comment_gifs', '0');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('allow_user_forum_categories', '0');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('forum_category_require_approval', '1');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('forum_category_limit_day', '1');
INSERT OR IGNORE INTO site_settings (key, value) VALUES ('forum_category_limit_week', '3');

ALTER TABLE forum_categories ADD COLUMN status TEXT NOT NULL DEFAULT 'approved';
ALTER TABLE forum_categories ADD COLUMN created_by INTEGER REFERENCES users(id) ON DELETE SET NULL;

CREATE TABLE IF NOT EXISTS forum_uploads (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    rel_path    TEXT NOT NULL UNIQUE,
    uploader_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    kind        TEXT NOT NULL DEFAULT 'image' CHECK (kind IN ('image', 'gif')),
    scope       TEXT NOT NULL DEFAULT 'topic' CHECK (scope IN ('topic', 'post')),
    attached    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX IF NOT EXISTS idx_forum_uploads_orphan ON forum_uploads(attached, created_at);
