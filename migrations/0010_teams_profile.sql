-- Расширение профилей команд: баннер (обои шапки) с прозрачностью, ссылки и блокировка администратором.
ALTER TABLE teams ADD COLUMN banner_url TEXT NOT NULL DEFAULT '';
ALTER TABLE teams ADD COLUMN banner_opacity INTEGER NOT NULL DEFAULT 35;
ALTER TABLE teams ADD COLUMN website_url TEXT NOT NULL DEFAULT '';
ALTER TABLE teams ADD COLUMN telegram_url TEXT NOT NULL DEFAULT '';
ALTER TABLE teams ADD COLUMN banned_at TEXT;
