# План переезда CanbanVoimaxHarness на нативный Rust GPU UI (GPUI)

## 1. Цель и принятые решения

- **Движок UI:** **GPUI + `gpui-kit` / `gpui-component`** (GPU-рендеринг Zed, нативный DirectX 11/12 на Windows, виртуальные списки, текстовые инпуты, markdown, вкладки, модалки, темы, 60–120 FPS без WebView и DOM).
- **Стратегия:** **Жёсткая замена Tauri** — перевод корня репозитория на Cargo Workspace (`crates/cvh-core` + `crates/cvh-app`), полное удаление WebView, Tauri, Vite, React, Tailwind и `node_modules`.
- **Объём:** **Полный функциональный паритет** — Kanban-доски, Drawer чата (стриминг, тулы, батчи, steer/stop, телеметрия), Subagents, Diff Viewer, Cortex-редактор, Hooks UI, Settings/Providers, проекты, i18n (EN/RU), светлая/тёмная темы.

> **Страховка перед стартом:** перед удалением Tauri зафиксировать текущее рабочее состояние на отдельной ветке/теге (например `archive/tauri-v1`), а саму миграцию вести в ветке `feat/gpui-migration`.

---

## 2. Инвентаризация текущей кодовой базы

| Слой | Текущее состояние | Объём |
|---|---|---|
| Rust backend (`src-tauri/src/`) | 8 модулей: `agent`, `commands`, `config`, `db`, `domain`, `git`, `hooks`, `llm` | **188 `.rs` файлов**, из них **55** используют `tauri::` (`AppHandle`, `Emitter`, `State<`) |
| IPC-контракт (`src-tauri/src/lib.rs`) | Тонкие обёртки вокруг `AppState` | **78 команд** |
| Frontend UI (`src/components/`) | 8 доменов: `layout`, `splash`, `board`, `card`, `drawer`, `cortex`, `settings`, `common` | **281 `.ts`/`.tsx` файл** (без тестов) |
| Frontend State (`src/stores/`) | 9 Zustand-сторов: `project`, `board`, `drawer`, `agentSession`, `cortex`, `settings`, `toolPolicy`, `theme`, `language` | Переносится напрямую в GPUI `Entity<T>` / `Global` |

**Главный плюс:** вся бизнес-логика (ReAct-цикл, SQLite WAL, worktrees, хуки, LLM-стриминг, провайдеры, компактор) уже написана на Rust и **не требует переписывания** — нужно только отвязать 55 файлов от `tauri::`.

---

## 3. Целевая архитектура Cargo Workspace

```text
CanbanVoimaxHarness/
├── Cargo.toml                    # Workspace root (resolver = "2")
├── crates/
│   ├── cvh-core/                 # Весь текущий backend без единой зависимости от tauri
│   │   ├── src/
│   │   │   ├── events.rs         # Typed EventBus (tokio::sync::broadcast::Sender<AppEvent>)
│   │   │   ├── service.rs        # Прямой Rust API вместо 78 #[tauri::command]
│   │   │   ├── agent/            # ReAct engine, subagents, steering, compactor, tools
│   │   │   ├── config/           # projects, providers, pipeline, agent_settings, tool_policy
│   │   │   ├── db/               # SQLite pool, migrations, task/dialog/context/telemetry repos
│   │   │   ├── domain/           # ids, state, serde
│   │   │   ├── git/              # diff, branches, worktrees, cvh_save/sync
│   │   │   ├── hooks/            # runner, sensor, process
│   │   │   └── llm/              # LlmClient, cache, usage, SSE streaming
│   └── cvh-app/                  # Нативный GPUI desktop binary (gpui-kit / gpui-component)
│       ├── assets/               # Встроенные шрифты Inter, JetBrains Mono, SVG-иконки
│       └── src/
│           ├── main.rs           # GPUI Application, Tokio runtime bridge, graceful exit + WAL checkpoint
│           ├── theme.rs          # Light/Dark палитры + zoom scale
│           ├── i18n.rs           # EN/RU словарь (const lookup)
│           ├── state/            # GPUI Entities (аналоги 9 Zustand-сторов + EventBus subscriber)
│           └── views/
│               ├── shell.rs      # Top bar, project switcher, theme/lang/zoom, splash
│               ├── board/        # Board tabs, columns, drag-and-drop cards, badges, modals
│               ├── drawer/       # Виртуализированная лента чата, tool/batch/thought/markdown карточки, steer bar
│               ├── subagents/    # Subagents sidebar + drill-down view
│               ├── diff/         # Branch/worktree diff viewer + image diff
│               ├── cortex/       # Редактор персон, правил, tool-policy
│               ├── hooks/        # Live hook logs, sensor status, hook popovers
│               └── settings/     # Providers catalog, Fetch Models, LLM settings
```

### Ключевые архитектурные принципы
1. **Zero IPC / Zero JSON-roundtrip для UI:** GPUI напрямую вызывает `Arc<CvhService>` в фоне (`cx.background_executor()` + общий `tokio::runtime::Runtime`) и получает типизированные Rust-структуры без сериализации 200+ карточек через IPC.
2. **Typed `EventBus` вместо `AppHandle::emit`:**
   - В `cvh-core` вводится `pub trait EventSink: Send + Sync` (или `EventBus(broadcast::Sender<AppEvent>)`) с типизированным enum `AppEvent` (`AgentOutput`, `AgentThought`, `AgentToolCall`, `AgentToolResult`, `AgentTelemetry`, `AgentFinished`, `SubagentSpawned`, `SubagentStatus`, `TaskUpdated`, `HookLog`, `SessionStatus`, ...).
   - В `cvh-app` один фоновый таск читает `broadcast::Receiver<AppEvent>`, батчит токен-дельты (раз в ~16ms / 1 кадр) и обновляет только конкретный `Entity<DrawerState>` — без перерисовки всей ленты.
3. **Истинная виртуализация длинных диалогов:** лента чата строится на `ListState` / `UniformList` в GPUI — при 500+ сообщениях в GPU-памяти и layout-дереве находятся только видимые на экране ~10–15 карточек.
4. **Нативные системные диалоги и уведомления:**
   - Выбор папки проекта (`select_project_folder`) → крейт `rfd` (нативный Windows File Dialog).
   - Системные уведомления Windows → `notify-rust` / существующий Windows Toast helper (`notifications.rs`).
   - Выход из приложения → отмена активных агентов (`cancel_all_agents_on_exit`) + `checkpoint_all_dbs(true)`.

---

## 4. Поэтапный план работ

### Фаза 0 — Подготовка и отвязка `cvh-core` от Tauri
- [x] Зафиксировать текущий рабочий Tauri-код в ветке `archive/tauri-v1`, создать ветку `feat/gpui-migration`.
- [x] Добавить проверку Cargo-графа на зависимости Tauri, Wry и WebView в Windows CI.
- [ ] Проверить тулчейн Windows для GPUI: MSVC Build Tools, `cmake --version`, `rustc --version` (`stable-x86_64-pc-windows-msvc`), проверить компиляцию минимального окна `gpui-kit` ("Hello Window").
- [ ] Создать Cargo Workspace (`Cargo.toml`) и перенести `src-tauri/src/` → `crates/cvh-core/`.
- [ ] Заменить `tauri::AppHandle` / `Emitter` во всех 55 файлах на `Arc<EventBus>` + `AppEvent`.
- [ ] Убрать `#[tauri::command]` и `tauri::State<'_, AppState>` из `commands/`, оформить фасад `CvhService` (все 78 операций как обычные `pub async fn`).
- [ ] Заменить `tauri-plugin-dialog` / `tauri-plugin-notification` на `rfd` + нативные уведомления.
- [ ] **Критерий готовности Фазы 0:** `cargo check -p cvh-core` и `cargo test -p cvh-core` полностью зелёные при **0 зависимостях от `tauri`**.

### Фаза 1 — Каркас GPUI-приложения, темы, шрифты и стейт
- [ ] Создать крейт `crates/cvh-app` с `gpui-kit` (или pinned `gpui` + `gpui-component`).
- [ ] Настроить встроенные ассеты: шрифты `Inter` + `JetBrains Mono`, SVG-иконки (вместо `lucide-react`).
- [ ] Реализовать `Theme` (Light/Dark 1-в-1 с текущими цветами `#fafafa`/`#0b0b0e`/`#17171b`) и UI Zoom (`Ctrl +`/`-`/`0`).
- [ ] Портировать словарь i18n (`EN` / `RU`).
- [ ] Реализовать мост `Tokio Runtime <-> GPUI AsyncApp` + подписчик `EventBus` с фрейм-батчинг буфером токенов (16ms).
- [ ] Реализовать `ShellView`: верхняя панель, `ProjectSwitcher` (список проектов, открытие/добавление через `rfd`, инициализация `.cvh`), Splash/Empty state, переключение темы и языка.
- [ ] **Критерий готовности Фазы 1:** приложение запускается нативным окном на GPU, открывает проекты из `~/.cvh/registry.json`, загружает доски и задачи из SQLite.

### Фаза 2 — Kanban-доска, карточки и модалки
- [ ] Реализовать `BoardState` (GPUI `Entity`): доски, колонки, задачи, поиск/фильтр, подсветка семейств подзадач.
- [ ] `BoardTabsHeader`: переключение досок, создание/удаление/редактирование доски.
- [ ] `KanbanColumn` + `KanbanCard`:
  - Drag-and-drop карточек между колонками и reorder внутри колонки через нативный GPUI drag/drop (`move_task_stage`, `reorder_task`).
  - Бейджи карточки: статус, таймер (`CardTimerBadge`), прогресс туду (`CardTodoProgress` + popover), подзадачи (`CardSubtaskBadge`), хуки (`CardHookNode` + popover), ветка (`baseBranch / branch`), модель (скрывается на `backlog`/`ready`/`done`).
- [ ] Контекстные меню колонки/стадии (переименование, выбор персоны, цвет/иконка, скрипт/хук) и карточки (запуск, пауза, удаление, перенос).
- [ ] Модалки: `CreateTaskModal` (с выбором `baseBranch`, вложениями, приоритетом), `CreateColumnModal`, `CreateBoardModal`.
- [ ] **Критерий готовности Фазы 2:** полный цикл управления доской и задачами без лагов, все изменения сохраняются в `boards.json` и SQLite.

### Фаза 3 — Agent Console Drawer (GPU-виртуализированный чат)
- [ ] Реализовать `DrawerState` (`Entity`): загрузка истории из SQLite, инкрементальное добавление чанков без полного копирования массива, хранение черновиков (`drafts`) и свернутых карточек.
- [ ] Виртуализированная лента чата на `ListState` (`DrawerActivityStream`):
  - `TaskObjectiveCard` (с превью картинок и `ImageLightboxModal`).
  - `ThoughtStreamCard` (сворачиваемый thinking-блок + таймер).
  - `ToolExecutionCard` (все типы тулов: `read_file`, `edit_file`, `write_file`, `execute_command`, `grep`, `glob`, `todo_write`, `load_rule`, `subagent`) + **пунктирная цепочка батч-тулов** (`Batch N/M`).
  - `AgentExplanationCard` и `TerminalResponseCard` с нативным Markdown-рендером и подсветкой кода.
  - `QuestionPromptCard` (интерактивные вопросы агента → `answer_agent_question`), `CompactedContextCard`, `StageSummaryCard`, `SteerDirectiveCard`, inline-индикатор `Waiting for connection` без фона.
- [ ] `DrawerSteerBar`:
  - Многострочный инпут (Enter / Shift+Enter), вставка и прикрепление изображений (clipboard paste + `rfd`).
  - Селектор `Provider / Model` (с корректным приоритетом для субагентов), `EffortSelector` (`Off`/`Low`/`Medium`/`High`), виджет `Tasks` (`todo_write`).
  - Кнопки `Run` / `Continue` / `Send` / `Stop` (с корректной областью действия для субагентов).
  - `ContextGauge` + телеметрия (turns, tok/s, context %, cache hit rate, ручной `Compact`).
- [ ] **Критерий готовности Фазы 3:** длинные диалоги на 500+ ходов скроллятся и стримят токены на 60–120 FPS без фризов.

### Фаза 4 — Subagents, Diff Viewer, Cortex и Hooks UI
- [ ] **Subagents:** боковая панель `SubagentsSidebar`, переключение в контекст субагента (drill-down + Esc назад), статус, ретрай, гранулярный Stop.
- [ ] **Diff Viewer:** список изменённых файлов worktree/ветки (`get_task_git_diff`), синтаксически подсвеченный unified/split diff в виртуализированном скролле, просмотр `get_task_image_diff`.
- [ ] **Cortex Editor:** дерево персон (`.cvh/agents/*`), глобальных правил (`.cvh/rules/*`), создание/переименование/удаление персон, смена цвета и иконки, редактор `persona.md` и `setting`, редактор `tool-policy` и кастомных тулов, git-статус и `cvh_git_save`.
- [ ] **Hooks UI:** отображение статусов хуков на колонках и карточках, живые логи хуков в реальном времени.
- [ ] **Критерий готовности Фазы 4:** все вспомогательные панели и редакторы работают с полным паритетом.

### Фаза 5 — Settings/Providers, зачистка Tauri и релизная сборка
- [ ] `SettingsModal`: список провайдеров, `ProviderEditor` (API key, Base URL, Protocol, `Fetch Models`, `ProviderModelPicker`, добавление/удаление моделей), общие настройки LLM.
- [ ] Полное удаление Tauri и JS-инфраструктуры:
  - Удалить `src/`, `src-tauri/` (после переноса в `crates/`), `package.json`, `pnpm-lock.yaml`, `vite.config.ts`, `tsconfig.json`, `index.html`, `dist/`, `node_modules/`.
  - Обновить `.github/` CI, `scripts/` и `.cvh/` хуки/правила (убрать `pnpm`/`vitest`/`oxlint`/`tsc`, оставить `cargo`/`mbx`).
- [ ] Сборка Windows release binary (`cargo build --release -p cvh-app`) + иконка приложения (`.rc` / `winres`).
- [ ] Полный сквозной прогон: `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, ручная проверка всех сценариев (Gemini API, батчи, субагенты, длинный чат 200+ ходов, diff, cortex, хуки, перезапуск).

---

## 5. Риски и на что обратить внимание

1. **Сборка Rust в текущем Windows-окружении:** перед стартом Фазы 0 нужно проверить, почему `build.rs` у `libc`/`indexmap` падал в изолированной оболочке, и убедиться, что `cargo check --workspace` и `cmake` работают стабильно.
2. **Паритет Markdown & Diff в GPUI:** `gpui-component` предоставляет базовый `TextView::markdown` и виртуализированные списки, но кастомные элементы (интерактивные бейджи тулов, lightbox для картинок, diff-блоки) потребуют аккуратной композиции на примитивах GPUI.
3. **Горячие клавиши и кириллица (IME) на Windows:** на Фазе 1 обязательно проверить ввод на русской раскладке, `Ctrl+C`/`Ctrl+V` (включая вставку скриншотов из буфера обмена в steer-бар) и `Esc`-навигацию.
4. **Не удалять старый UI до готовности Фазы 5:** хотя итогом является жёсткая замена Tauri, физическое удаление `src/` лучше выполнить именно в Фазе 5 — так по ходу Фаз 1–4 старый код служит эталонной спецификацией всех крайних случаев и стилей.
