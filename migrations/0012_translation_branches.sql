-- Stage D: Ветки переводов по командам + права/лимиты команд на добавление тайтлов и глав.
ALTER TABLE chapters ADD COLUMN team_id INTEGER REFERENCES teams(id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_chapters_series_team ON chapters(series_id, team_id, status, number);

INSERT OR IGNORE INTO site_settings (key, value) VALUES
    ('translation_branches_enabled', '0'),
    ('teams_can_create_series', '0'),
    ('teams_can_upload_chapters', '1'),
    ('team_series_limit_day', '2'),
    ('team_chapters_limit_day', '10');
