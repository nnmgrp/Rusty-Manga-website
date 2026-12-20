-- Комментарии к страницам: page IS NULL — комментарий к главе, 1..N — к конкретной странице.
ALTER TABLE comments ADD COLUMN page INTEGER CHECK (page IS NULL OR page >= 1);
CREATE INDEX IF NOT EXISTS idx_comments_chapter_page
    ON comments(chapter_id, page, pinned DESC, created_at DESC, id DESC);
