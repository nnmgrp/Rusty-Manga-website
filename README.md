# manga-site

Сайт-каталог манги на Rust (Axum + Askama + SQLite/sqlx) и витрина для виджета `<manga-reader>` из соседнего репозитория `../GLM_0.2.0` (GitHub `nnmgrp/Manga-RUST-Viewer`). У сайта собственный `Cargo.lock` и независимые зависимости.

## Что уже есть (Этапы 1–2)

- SSR-страницы: каталог `/` (поиск, фильтры, темы), расписание обновлений `/updates`, страница тайтла `/manga/{slug}` (описание, главы, «Читать» / «Продолжить», добавление в библиотеку, оценка 1–10, отметка «прочитано»), библиотека `/library` (вкладки «Все / Читаю / В планах / Прочитано», бейдж непрочитанных), история чтения `/history` (прогресс по главам, очистка истории);
- страница чтения `/read/{chapter_id}` с `<manga-reader>` (сборка читалки раздаётся с `/static/mrv/`): боевые комментарии через `/api/comments` (`comments-api`, `comments-credentials="same-origin"`, при входе — `comments-me` и `comments-csrf`) и сохранение прогресса по событиям `mrv-page-change` (отправка с задержкой 350 мс) / `mrv-chapter-end` (сразу, `finished: true`);
- авторизация: регистрация и вход (`argon2`), `HttpOnly`-сессии (`mrv_session`, 30 дней), CSRF-токен на сессию (заголовок `X-CSRF-Token` для API, скрытое поле `_csrf` для форм). Первый зарегистрированный аккаунт автоматически получает роль `admin`; роли `user` / `mod` / `admin`;
- `/admin` доступна только роли `admin` (гость уходит на `/login?next=/admin`, остальные получают 403): создание тайтлов (обложка, жанры, направление чтения), загрузка глав архивом `.cbz`/`.zip` или пачкой картинок (натуральная сортировка имён, размеры `width`/`height` через `image`), черновики/публикация глав, удаление тайтлов и глав, просмотр загруженного;
- `/api/comments` по `COMMENTS-CONTRACT.md`: список с курсорной пагинацией (`pin:id`, лимит 1..50, по умолчанию 20), создание (до 2000 символов, проверка мута), лайки по пользователям (переключатель), закрепление/скрытие/восстановление и удаление с записью в `moderation_log`, жалобы в `comment_reports` без дублей (статус `open`); скрытый текст виден только модераторам, удалённый не отдаётся никому;
- API прогресса и пользовательских действий: `POST /api/progress`, `POST /manga/{slug}/library`, `POST /manga/{slug}/chapters/{id}/toggle-read`, `POST /history/clear`;
- CLI-команды: `cargo run -- import <slug> <номер> <папка> [название]` (импорт главы из локальной папки) и `cargo run -- set-role <username> <user|mod|admin>` (смена роли);
- SQLite-схема (`migrations/0001_init.sql`): пользователи, сессии, библиотека, прогресс, комментарии, лайки, жалобы, журнал модерации.

## Запуск

Нужны Rust (stable) и собранный `dist/` читалки (он уже лежит в `../GLM_0.2.0/dist`; пересобрать: `cd ../GLM_0.2.0 && trunk build --release && cargo run --release -p embed-loader -- dist`).

```bash
cp .env.example .env   # BIND, DATABASE_URL, MEDIA_DIR, MRV_DIST_DIR, COOKIE_SECURE
cargo run
```

`COOKIE_SECURE=false` оставляйте на локальном `http://127.0.0.1:3000`, на проде за HTTPS — `true`.

Сайт поднимется на `http://127.0.0.1:3000/`:

- `/` — каталог;
- `/updates` — последние опубликованные главы;
- `/library`, `/history` — библиотека и история чтения (требуют входа);
- `/login` — вход и регистрация;
- `/manga/{slug}` — страница тайтла;
- `/read/{chapter_id}` — чтение;
- `/admin` — создание тайтлов и загрузка глав (только для роли `admin`).

По умолчанию `MRV_DIST_DIR=../GLM_0.2.0/dist`, база — `data/site.db`, медиа — `data/media/` (в `.gitignore`).

## Структура

- `src/main.rs` — роутер Axum, статика `/static`, `/static/mrv`, `/media`, лимиты тела запроса, кэш-заголовки;
- `src/config.rs`, `src/db.rs` — конфигурация и пул SQLite (WAL, `foreign_keys=ON`, миграции);
- `src/auth.rs` — `argon2`, сессии (`mrv_session`), CSRF, `OptionalUser`, `NavContext`;
- `src/models.rs` — строки БД и модели контракта `<manga-reader>`;
- `src/media.rs` — сохранение обложек/страниц, ZIP/CBZ, натуральная сортировка, размеры изображений, slug;
- `src/cli.rs` — импорт главы из локальной папки и `set-role`;
- `src/routes/` — `pages.rs` (SSR: каталог, тайтл, чтение, библиотека, обновления, история), `auth_routes.rs` (вход/регистрация/выход), `reader_api.rs` (манифесты), `user_api.rs` (прогресс, библиотека, отметка «прочитано», очистка истории), `comments.rs` (боевой `/api/comments`), `admin.rs` (админка);
- `templates/` — Askama-шаблоны; `static/` — `site.css`, `site.js`.

## Дальше

Этап 3: контур модерации `/mod/reports` (очередь жалоб, статусы `resolved`/`dismissed`), муты и баны пользователей, журнал модерации в интерфейсе, редактирование тайтлов и глав.
