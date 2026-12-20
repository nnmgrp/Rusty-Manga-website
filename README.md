# Rusty-Manga-website

Проект для любителей фанатских переводов и фанатских проектов на Rust.

Репозиторий служит живым примером реализации и интеграции встраиваемой Rust-читалки [nnmgrp/Manga-RUST-Viewer](https://github.com/nnmgrp/Manga-RUST-Viewer) — веб-компонента `<manga-reader>` (Rust + WebAssembly) с тремя режимами чтения, RTL/LTR, темами, главами и комментариями — в целях изучения и упрощения её подключения к сайтам.

## Сборка и запуск

### Что потребуется
- Rust (stable) и `cargo`
- Для сборки встроенной читалки [Manga-RUST-Viewer](https://github.com/nnmgrp/Manga-RUST-Viewer): target `wasm32-unknown-unknown` и `trunk`

### 1. Собрать читалку (`<manga-reader>`)
```bash
git clone https://github.com/nnmgrp/Manga-RUST-Viewer.git
cd Manga-RUST-Viewer
rustup target add wasm32-unknown-unknown
cargo install trunk # если ещё не установлен
trunk build --release
cargo run --release -p embed-loader -- dist
```
После сборки появится папка `dist/` с файлом `embed.js`.

### 2. Настроить и запустить сайт
```bash
git clone https://github.com/nnmgrp/Rusty-Manga-website.git
cd Rusty-Manga-website
cp .env.example .env
```
На Windows (PowerShell):
```powershell
Copy-Item .env.example .env
```

Проверь переменные в `.env`:
```env
BIND=127.0.0.1:3000
DATABASE_URL=sqlite://data/site.db
MEDIA_DIR=data/media
LOG_DIR=data/logs
MRV_DIST_DIR=../GLM_0.2.0/dist   # укажи путь к dist/ собранной читалки
RUST_LOG=manga_site=info,tower_http=info
COOKIE_SECURE=false               # true только за HTTPS (прокси / Cloudflare Tunnel)
TRUST_PROXY=false                 # true за reverse-proxy / Cloudflare Tunnel
PUBLIC_BASE_URL=                  # например https://manga.example.com для OG и /feed.xml
```

Запуск (миграции БД из `migrations/` применяются автоматически при старте):
```bash
cargo run            # режим разработки
cargo run --release  # релизная сборка
cargo test           # прогон тестов
```
По умолчанию сайт откроется на `http://127.0.0.1:3000`. Чтобы слушать локальную сеть, укажи `BIND=0.0.0.0:3000`.

### Полезные CLI-команды
```bash
cargo run -- set-role <username> <user|mod|admin>   # выдать роль пользователю
cargo run -- import <slug> <num> <folder> [title]   # импорт главы из папки
cargo run -- rebuild-thumbs [--force]               # пересобрать миниатюры обложек
cargo run -- backup [output_path]                   # горячий бэкап SQLite
cargo run -- check-media [--prune]                  # найти (и удалить) осиротевшие/битые медиа
```

## Заметка тестерам

- Это учебно-экспериментальный проект в активной разработке: возможны баги, неровности вёрстки и изменения поведения между обновлениями.
- После `git pull` достаточно перезапустить сервер — новые миграции SQLite применятся сами.
- Если после обновления осталась старая вёрстка или скрипты, сделай жёсткое обновление страницы / сбрось кеш браузера.
- При проверке по локальному HTTP (`http://192.168.x.x:3000`) оставляй `COOKIE_SECURE=false`, иначе браузер не сохранит авторизацию.
- Настройка разделов (форум, команды, ветки переводов, лимиты, режимы регистрации и инвайты) доступна администратору в `/admin?tab=settings`.
- В баг-репортах по возможности указывай: устройство и браузер (телефон / планшет / ПК, ориентация), URL страницы, шаги воспроизведения и скриншот или короткое видео. Логи сервера сохраняются в `data/logs` (или каталог из `LOG_DIR`).

## To be done

- CloudFlared мост (публикация сайта через Cloudflare Tunnel)
- Интеграция с Telegram-аккаунтами (вход, регистрация и синхронизация профиля)
- Доработка карточек
- Доработка форума
- Исправление багов

## Коммиты

- `2f6e7e4` (2026-12-21) — Update README with description, To be done list and all commits
- `6562d8a` (2026-12-21) — Fix shadowed mobile CSS cascade (2-col grid, search width) and admin forum touch scroll
- `df4fdee` (2026-12-21) — Fix mobile layout, safe-area insets, iOS input zoom and touch targets
- `bb2e3d6` (2026-12-21) — Stage D: translation branches, reader ?team isolation, team series creation and limits
- `0b7cc69` (2026-12-21) — Upgrade catalog with sorting, pagination, poster badges and lazy expandable chapters list
- `fec641c` (2026-12-21) — Redesign Admin Settings registration & invite codes card from mockup
- `78886be` (2026-12-21) — Stage C: local MD images with XHR multi-upload/GIF flag, user category requests and compact Admin Forum
- `f8e2106` (2026-12-21) — Stage B: compact Admin Content registry with KPI, pagination, modals and /manga quick chapter upload
- `56f1bb6` (2026-12-21) — Redesign Admin News tab (5fr/7fr grid, server Markdown preview, draft/edit modal, search & filter)
- `5de1fff` (2026-12-21) — Redesign account appearance settings card from mockup with live sepia preview
- `43fe492` (2026-12-21) — Stage A: fix layouts, add styled file pickers, shared Markdown for news/teams and synced Sepia theme
- `a6bf9c1` (2026-12-21) — Sync site and reader themes bidirectionally, add reader mode prefs, center topic editor and keep collapsed theme button
- `5923043` (2026-12-21) — Add forum sliders popover, topic/post editing, Markdown on /forum/new and forum reports in /mod/reports
- `2fe6676` (2026-12-21) — Add team settings page (icon, wallpaper opacity, links), member kebab menu and admin ban/delete
- `19eccd9` (2026-12-21) — Fix reply chip/Send button, add forum_threaded_replies flag and Stage 5 teams foundations
- `81bcb33` (2026-12-20) — Compact single-row forum toolbar and match modal/comments/Markdown composer mockups
- `0e5b57c` (2026-12-20) — Redesign forum UI to match mockups: toolbar, splitter, roles, views, likes and bookmarks
- `4e46291` (2026-12-20) — Stage 4C+4D: forum routes, notifications, 3 view modes and responsive page/modal/split opening
- `3e39373` (2026-12-20) — Stage 4A+4B: tabbed admin panel, site flags, forum schema, WebP pipeline and categories CRUD
- `2092881` (2026-12-20) — Stage 3: site banner, announcements/changelog /news, rotating file logging and 512MB avatar decode limit
- `85e7fff` (2026-12-20) — Stage 1: site_settings, registration modes (open/approval/invite/closed), invites and mod approvals
- `0d68b46` (2026-12-20) — Raise avatar size to 512px without upscale and add interactive thumbnail crop selector
- `2edfe66` (2026-12-20) — Stage 2: user profiles, WebP avatars, comment history and reply notifications feed
- `73a081f` (2026-12-20) — Remove horizontal scroll in sidebar nav, topbar and admin cards
- `43834cd` (2026-12-20) — Lock app-shell to fixed inner scroll so sidebar, topbar and content never jitter on tablet
- `250bf9d` (2026-12-20) — Fix disappearing sticky topbar on tablet scroll by moving container-type off workspace
- `f1758c3` (2026-12-20) — Update README with latest commit
- `0608156` (2026-12-20) — Lock fixed sidebar with 100svh, fix mobile grid/meta/tap highlight, add lossy WebP presets and bulk recompress
- `0052a9d` (2026-12-20) — Merge origin/main and update README with commit list
- `7d64027` (2026-12-20) — Initial commit
- `0e0788c` (2026-12-20) — Add switchable inner/page scroll modes to eliminate tablet toolbar jump
- `d983efa` (2026-12-20) — Redesign mobile 4-tab nav with Menu sheet, clean search bar and pin 100dvh layout
- `3904de9` (2026-12-20) — Lock read.html body to fixed 100dvh to stop tablet viewport bounce
- `b365128` (2026-12-20) — Raise thumb decode limit to 512MB and add click-to-zoom full cover on detail page
- `71fcdbe` (2026-12-20) — Add OpenGraph previews, Atom feed, robots.txt and 404 fallback
- `67ff1ee` (2026-12-20) — Add check-media CLI command with optional --prune
- `a4a94e7` (2026-12-20) — Add account password change and logout-all-sessions
- `47eac19` (2026-12-20) — Add SQLite WAL tuning and hot backup CLI command
- `f4557e6` (2026-12-20) — Add cover cache-busting, TRUST_PROXY rate-limit IP and security headers
- `214447e` (2026-12-20) — Add cover thumbnail compression and rebuild-thumbs CLI command
- `3b11532` (2026-12-20) — Harden auth: rate limits, spawn_blocking Argon2, role-based remember-me and session cleanup
- `7b2dcd8` (2026-12-20) — Polish read page: comments=closed, sync theme bg, preload and Zen fade-in
- `b6477e1` (2026-12-20) — Add page comments support to comments API
- `96a34d7` (2026-12-19) — Fix: stored XSS in ban confirm, cover overwrite deletion, moderation role hierarchy, edit notices and mod UI fixes
- `e87cab3` (2026-12-19) — Stage 3: moderation hub (reports queue, mutes/bans, audit log) and editing for series and chapters
- `5f1f174` (2026-12-19) — Fix: count started chapters as unread, gate drafts by role, hide guest unread dots, harden progress fetch and next-path
- `28fd49e` (2026-12-19) — Stage 2: auth with HttpOnly sessions and CSRF, live comments API, reading progress, library/history/updates, admin role gate
- `fdff40a` (2026-12-19) — Stage 1: Axum site skeleton, catalog, reader API, admin uploads and CLI import
