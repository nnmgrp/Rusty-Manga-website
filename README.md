# manga-site

Сайт-каталог манги на Rust (Axum + Askama + SQLite/sqlx) и витрина для виджета `<manga-reader>` из соседнего репозитория `../GLM_0.2.0` (GitHub `nnmgrp/Manga-RUST-Viewer`). У сайта собственный `Cargo.lock` и независимые зависимости.

## Что уже есть (Этап 1)

- SSR-страницы: каталог `/` (поиск, фильтры, темы) и тайтл `/manga/{slug}` (описание, главы, «Читать»);
- страница чтения `/read/{chapter_id}` с `<manga-reader>` (сборка читалки раздаётся с `/static/mrv/`);
- API для читалки: `GET /api/chapters/{id}/manifest.json` и `GET /api/series/{slug}/chapters.json`;
- `/admin`: создание тайтлов (обложка, жанры, направление чтения), загрузка глав архивом `.cbz`/`.zip` или пачкой картинок (натуральная сортировка имён, размеры `width`/`height` через `image`), черновики/публикация глав, удаление тайтлов и глав, просмотр загруженного;
- CLI-импорт локальной папки: `cargo run -- import <slug> <номер> <папка> [название]`;
- SQLite-схема с заделом под следующие этапы (`migrations/0001_init.sql`): пользователи, сессии, библиотека, прогресс, комментарии, лайки, жалобы, журнал модерации.

## Запуск

Нужны Rust (stable) и собранный `dist/` читалки (он уже лежит в `../GLM_0.2.0/dist`; пересобрать: `cd ../GLM_0.2.0 && trunk build --release && cargo run --release -p embed-loader -- dist`).

```bash
cp .env.example .env   # BIND, DATABASE_URL, MEDIA_DIR, MRV_DIST_DIR
cargo run
```

Сайт поднимется на `http://127.0.0.1:3000/`:

- `/` — каталог;
- `/admin` — создание тайтлов и загрузка глав;
- `/manga/{slug}` — страница тайтла;
- `/read/{chapter_id}` — чтение.

По умолчанию `MRV_DIST_DIR=../GLM_0.2.0/dist`, база — `data/site.db`, медиа — `data/media/` (в `.gitignore`).

## Структура

- `src/main.rs` — роутер Axum, статика `/static`, `/static/mrv`, `/media`, кэш-заголовки;
- `src/config.rs`, `src/db.rs` — конфигурация и пул SQLite (WAL, `foreign_keys=ON`, миграции);
- `src/models.rs` — строки БД и модели контракта `<manga-reader>`;
- `src/media.rs` — сохранение обложек/страниц, ZIP/CBZ, натуральная сортировка, размеры изображений, slug;
- `src/cli.rs` — импорт главы из локальной папки;
- `src/routes/` — `pages.rs` (SSR), `reader_api.rs` (манифесты), `admin.rs` (админка);
- `templates/` — Askama-шаблоны; `static/` — `site.css`, `site.js`.

## Дальше

Этап 2: пользователи и `HttpOnly`-сессии + CSRF (передача в `<manga-reader>` через `comments-csrf` и `comments-credentials`), сохранение прогресса по событиям `mrv-page-change`/`mrv-chapter-end`, боевой `/api/comments` на SQLite по `COMMENTS-CONTRACT.md`. Затем Этап 3: админка черновиков и контур модерации `/mod/reports`.
