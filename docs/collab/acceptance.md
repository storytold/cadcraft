# Приёмка CADCraft — трассировка критериев TASK.md

- Дата: 2026-12-14 (обновлено 2026-12-22 по фактам §5.61–§5.62, §5.76).
- Кодовая голова: `184fa5af` (merge `origin/main` `77c3a2e4` в
  `feat/collab-adapter-cadcraft`; инкремент 40 — `efe84597`, 41 — `e6c4392b`);
  docs поверх кода — `960dd501` и этот коммит. Truth `collab/integration` =
  голова `feat/collab-adapter-cadcraft`; behind `origin/main` — 0.
  PR #3937 `OPEN`, `MERGEABLE`, `CHANGES_REQUESTED` (must-fix `.github` = main,
  push заблокирован workflow scope), база `main`, нерезолвнутых тредов 0.
- Гейт: `cargo xtask ci` на `agents` — 8/8 на `184fa5af` (nextest 7816 passed,
  24 skipped) и 7/7 на `2698196a` (#4091, 7536 passed), §5.76; env гейта —
  STATUS §5.44.
- Пины: `craft-live`/`craft-crdt`/`craft-live-relay` — `storytold/craft-libs`
  `83724dbd`; `craft-cloud`/`craft-cloud-ui` — `storytold/craft-libs`
  `85856141`; re-pin ждёт мержа `craft-libs`.
- Браузерная приёмка: `apps/cadcraft-web/tests/browser/acceptance.mjs` на
  headless Chromium (SwiftShader), release-сборка `trunk build --features
  collab`; 18 проверок, артефакты — `.craft/artifacts/cadcraft/20261214/`.
  Команда и измеренные значения — STATUS §5.51/§5.53, критерии 1/2/4/6/7
  ниже.
- Обозначения: ✅ — критерий закрыт и есть исполняемое доказательство;
  ◐ — закрыт частично, дыра записана и назначен следующий инкремент.

## Сводка

| # | Критерий (TASK.md:112–122) | Итог | Главное доказательство |
|---|---|---|---|
| 1 | Два и более клиента одновременно редактируют один чертёж | ✅ | `collab-client/tests/it/live.rs::two_clients_converge_through_the_contract`; `collab-server/tests/it/main.rs::two_sessions_converge_through_one_room`; браузер — `apps/cadcraft-web/tests/browser/acceptance.mjs` |
| 2 | Курсоры/выделения/участники видны | ✅ | участники — `ui-egui/src/collab.rs` (окно Participants); курсор — `CanvasState::pointer` → `Collab::publish_place`, выделение — `Session::selection()` → `publish_selection`, чужие — `canvas.rs::paint_peers`; тесты §2; браузер §2 |
| 3 | Сущности, слои и блоки сходятся без потерь | ✅ | `crates/collab/src/tests.rs`, `collab-client/tests/it/room.rs`, `collab-server/tests/it/big.rs` (12 000 линий); `Texts` для `TEXT`/`ATTDEF` — `collab-client/src/text.rs` (инкремент 40, §5.61) |
| 4 | Reconnect работает | ✅ | `collab-client/tests/it/main.rs::a_closed_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order`; `room.rs::a_reconnect_resumes_the_session_and_keeps_the_lock`; браузер §4 |
| 5 | Undo/redo на пользователя | ✅ | `collab-client/src/history.rs`; `room.rs::a_peers_change_does_not_take_away_this_participants_undo`, `undo_survives_a_reconnect`, `redo_brings_a_step_again_and_a_new_change_clears_it`, `undo_of_a_new_layer_is_not_recorded_as_a_new_step`; одиночный undo — `engine/tests/undo_control.rs` |
| 6 | Viewer не может редактировать | ✅ | сервер, клиент и UI гейтят; см. §6 |
| 7 | Commit создаёт новую версию, исходная сохраняется | ✅ | `collab-commit` `plan`/`Publication`/`Answer`; кабинет на `craft-cloud` (`Entry`/`Fault`/`Event::Saved`, инкремент 41, §5.62); `a_room_commit_opens_in_a_third_party_reader`; браузер §7 |
| 8 | Есть предупреждение о неподдерживаемых сущностях | ✅ | `doc/src/unsupported.rs`; `collab-commit/tests/it/unsupported.rs`; окно Participants |
| 9 | Одиночный режим не сломан; фича за флагом | ✅ | `default = []` в `apps/cadcraft` и `ui-egui`; `Collab::disabled`; см. §9 |
| 10 | RFC, протокол, тесты, документация | ✅ | RFC-0020 в `storytold/craft-contrib`; ADR 0001–0010; `adapters.md`; `STATUS.md`; 8/8 |
| 11 | PR в `storytold/cadcraft` | ✅ | #3937 `OPEN/MERGEABLE` head `960dd501`; #4091 `MERGEABLE` head `2698196a`; #3935 `MERGED` 2026-12-19 |

## 1. Два и более клиента одновременно редактируют один чертёж — ✅

- Контракт: `collab-client/tests/it/live.rs::two_clients_converge_through_the_contract`
  — две сессии через `LiveRelay`, каждая видит change set другой.
- Комната: `collab-server/tests/it/main.rs::two_sessions_converge_through_one_room`;
  `metrics.rs::two_clients_are_present_and_their_commands_are_counted`.
- Реплики: `collab-client/tests/it/room.rs::two_rooms_converge_through_the_tail`.
- Масштаб: `collab-server/tests/it/big.rs::a_large_drawing_joins_in_chunks_and_a_large_change_set_applies`
  — 12 000 + 12 000 линий, join 0.4 мс, submit+apply 304 мс, догон пира 109 мс.
- Одновременность записи сериализована scope-lock'ом `drawing`; это ограничение
  движка (нет operation-level scope), а не отсутствие второго клиента.
- Браузер: `acceptance.mjs` — две страницы одного `?room=plan.dxf` на
  release-бандле (`--features collab`) через `cadcraft-relay`; линия Bob
  доходит до Ann без перезагрузки (1 сущность, версии равны).

## 2. Курсоры/выделения/участники видны — ✅

- Участники — окно `Participants` (`crates/ui-egui/src/collab.rs`): имя, роль,
  пространство, слой и, если пришёл, курсор. Presence — latest-wins per window,
  TTL 30 с; релей отдаёт последнее значение на вид.
- Курсор — `CanvasState::pointer` (мировая точка под указателем, model space или
  лист) → `CadApp::live_tick` → `Collab::publish_place` (presence-такт 200 мс,
  покоящийся указатель не шлётся) → `LiveRoom::announce_place`, контрактный вид
  `cursor` с `Place { space, layer, cursor }`.
- Выделение — `Session::selection()` → `Collab::publish_selection` →
  `LiveRoom::announce_selection`, контрактный вид `selection` с
  `Selection { space, handles }` (handles таблицы чертежа, ADR 0002); набор
  сортируется и уникализуется, поэтому тот же набор — те же байты и повтор не
  идёт в сеть.
- Канва — `crates/ui-egui/src/canvas.rs::paint_peers`: кольцо с именем в цвете
  участника и пунктирная подсветка его handles, только в опубликованной
  вкладке; в активном MSPACE подсветка пропускается (там модель рисуется из
  своего списка), курсор рисуется.
- Выход — `LiveRoom::leave` (из `Collab::stop` и `CadApp::shutdown_shared_session`
  в `on_exit` приложения) снимает место и выделение в релее.
- Чужая правка выделение не сбрасывает: `DocState::adopt_live` оставляет
  handles, пережившие change set.
- Viewer видит presence и публикует своё место, но не пишет: релейный отказ и
  клиентский гейт те же, что в п.5.
- Одиночный режим: без сессии (feature `collab` выключен по умолчанию, или нет
  `CADCRAFT_LIVE_*`) `participants` пуст и канва не рисует ничего.
- Исправлена дыра §5.40: `Place` больше не живёт в `ui-egui`; кодировка,
  декодировка и сводка видов — в `collab-client` (`presence.rs`), поэтому два
  клиента проверяются без UI.
- Браузер: реальный указатель на канве (SwiftShader) ставит
  `CanvasState::pointer` (мир `[6,4.5]`); Ann читает курсор Bob и его
  выделение `[\"100\"]` через `collab.inspect`; скриншот
  `ann-sees-bob.png` в артефактах.

Тесты: `collab-client/tests/it/room.rs::a_peer_sees_the_cursor_and_selection_and_a_leave_takes_them`,
`::a_viewer_publishes_presence_and_feeds_nothing`; unit `presence.rs::both_kinds_make_one_row_and_a_selection_alone_is_a_peer`,
`::a_selection_encodes_in_table_order`; `ui-egui/canvas/tests.rs::a_peer_cursor_and_selection_are_painted_on_the_canvas`,
`::a_peer_is_painted_only_in_the_space_it_published`;
`engine/doc_state.rs::adopt_live_replaces_the_drawing_and_drops_the_old_history`.

## 3. Сущности, слои и блоки сходятся без потерь — ✅

- Геометрия и change set: `crates/collab/src/tests.rs::diff_and_apply_round_trip`,
  `a_change_set_round_trips_through_json`, `a_new_draw_order_is_a_move_not_a_rebuild`.
- Блоки: `a_block_definition_travels_with_its_objects` — определение едет целиком,
  включая вложенные объекты; `ui-egui` join не теряет блок.
- Слои: `renaming_a_layer_is_one_change_without_replacing_its_objects`,
  `deleting_a_layer_takes_its_objects_in_one_change`,
  `a_renamed_layer_keeps_its_property_edit`,
  `deleting_a_layer_cascades_objects_constraints_groups_and_clips`; на репликах —
  `collab-client/tests/it/room.rs::a_layer_travels_with_its_objects`,
  `a_layer_rename_keeps_its_objects_on_every_replica`.
- Таблицы, стили, layout'ы, constraints, группы, hatch/clip: `crates/collab/src/tests.rs`
  (73 unit-теста), `TableRegistry`/`TableRenames` в `engine/src/records.rs`.
- Сходимость через контракт: `collab-server/tests/it/live.rs::a_command_through_the_contract_converges_at_a_peer`.
- Тексты и атрибуты (инкремент 40, §5.61): `collab-client/src/text.rs` —
  адреса `cadcraft:text/<HANDLE>` (`TEXT`) и `cadcraft:attdef/<HANDLE>/<TAG>`
  (`ATTDEF`); две комнаты сходятся на обоих видах, viewer получает отказ,
  текст переживает реконнект (`Resume` несёт `drafts`), `EntityDelete` и
  геометрическая правка упорядоченного пути выигрывают; юнит +2,
  `room.rs` +3, `ui-egui/collab_text` 6 (`TEXT`/`ATTDEF`, многострочность
  только у `MTEXT`, сходимость всех четырёх видов адресов, viewer).
- Граница модели: объекты, которые CADCraft не моделирует, не теряются, а
  предупреждаются — §8.

## 4. Reconnect работает — ✅

- Outbox и повтор: `collab-client/tests/it/main.rs::a_closed_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order`,
  `a_repeated_answer_settles_a_reconnecting_session`,
  `a_closed_host_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order`.
- Resume сохраняет идентичность и замок: `live.rs::a_resume_keeps_identity_and_locks`,
  `room.rs::a_reconnect_resumes_the_session_and_keeps_the_lock`.
- Сервер повторяет неотвеченный запрос из окна: `collab-server/tests/it/main.rs::a_reconnect_resends_the_unanswered_request_and_the_room_replays_it`.
- Разрыв/дыра лечится снапшотом: `a_snapshot_puts_the_replica_back_in_step_and_resends_the_outbox`,
  `a_gap_is_repaired_by_the_room_snapshot`; клиент сам просит snapshot.
- Приложение: `apps/cadcraft/src/main.rs::pump_live` переподключается через 2 с и
  зовёт `CadApp::resume_live`; `Collab::resume_live` покрыт unit-тестом.
- Браузер: `GET /close` на `cadcraft-relay` рвёт все сокеты; страница
  поднимает новый сокет, возобновляет сессию под прежним id и правка,
  сделанная во время обрыва, доезжает до пира (версия 2 у обоих).

## 5. Undo/redo на пользователя — ✅

- Одиночный режим: undo/redo движка работают и покрыты
  `crates/engine/tests/undo_control.rs`, `undo_layout_tab.rs`, `dview.rs` и др.
- Общая сессия: `crates/collab-client/src/history.rs` — `LiveHistory` хранит
  собственные шаги участника как change set'ы (forward и inverse). Публикация
  записывается на принятом `submit` (`LiveRoom::tick`), inverse считается из
  двух чертежей через `diff_all` с обращёнными `TableRenames`, а `undo`/`redo`
  накладывают его на текущий чертёж — чужая правка, сделанная после шага,
  остаётся. Шаг, чьи объекты пир удалил или заменил, отбрасывается.
- Reconnect несёт историю (`Resume`), `resync` её сохраняет; `Tick.applied` и
  `DocState::adopt_live` чистят только snapshot-стек движка, который описывал
  старую копию, — per-user стек живёт в адаптере и от чужих change set'ов не
  зависит.
- UI: `CadApp::run`/`start`/`cmdline_or` перехватывают `u`/`undo`/`redo` в
  включённой сессии, публикуют непубликованное и адоптируют результат; viewer
  идёт прежним отказом.
- Тесты: `room.rs::a_peers_change_does_not_take_away_this_participants_undo`
  (Ann и Bob, undo Ann удаляет только её точку), `undo_survives_a_reconnect`,
  `redo_brings_a_step_again_and_a_new_change_clears_it`; история движка на
  adopt по-прежнему покрыта `adopt_live_replaces_the_drawing_and_drops_the_old_history`.

## 6. Viewer не может редактировать — ✅

- Сервер: `collab-server/tests/it/main.rs::a_viewer_is_refused_before_the_command_runs`;
  `live.rs::a_command_needs_its_scope_lock_and_a_viewer_cannot_write`;
  текст — `a_text_is_scoped_to_its_document_and_created_first`,
  `only_an_editor_is_a_text_writer`.
- Клиент: `collab-client/tests/it/live.rs::a_viewer_cannot_write_and_a_refused_body_moves_no_version`;
  `room.rs::a_viewer_does_not_feed_the_drawing`.
- UI: `ui-egui/src/collab.rs::a_viewer_may_not_change_the_drawing`,
  `an_editor_may_change_the_drawing`; гейт стоит в `CadApp::run`, `start` и
  `cmdline_or` (`lib.rs:695–790`), плюс `can_edit` и отказ текстовой записи.
- Роль ставит хост из credential, тело запроса её не задаёт (ADR-0008).
- Браузер: токен `view.vic` штампует роль `viewer`; `cmdline.input` линии
  получает отказ, ни один чертёж не меняется (ни Ann, ни Vic). Гейт UI —
  `cmdline_or`; сервер отвечает `ReadOnly` (host-тест).

## 7. Commit создаёт новую версию, исходная сохраняется — ✅

- `collab-commit/src/lib.rs::plan` пишет байты из авторитетного чертежа на его
  `version`; `cabinet.rs::Publication` несёт `version`, `sha256` и
  `expected_version` (etag предыдущего коммита), а с инкрементом 36 — и оба
  списка ADR-0009 (`notSaved`/`unsupported`) для аудита кабинета;
  `Answer::Saved { etag, lists }` — новая версия, `Answer::Conflict { lists }` —
  предыдущая остаётся, байты сохраняются как копия (`Answer::keeps_copy`),
  `Answer::Refused { reason, lists }` — ничего не опубликовано, но потери
  названы.
- `may_publish` не публикует молча файл с потерями (`not_saved`): кабинет
  сохраняет предыдущую версию (ADR-0009).
- Конформанс: `collab-commit/tests/it/main.rs::a_room_commit_opens_in_a_third_party_reader`
  — комната на версии 2, DXF открывается в LibreOffice Draw (env-gated
  `CRAFT_SOFFICE=1`); unit-тесты `cabinet.rs` — первый коммит без precondition,
  конфликт и оба списка в job/ответе; `tests/it/publication.rs` — прокси и
  форматная потеря в одном плане; `collab-server/tests/it/main.rs::every_committed_version_is_journaled_once`.
- Кабинет на общем `craft-cloud` (инкремент 41, §5.62): `Publication` несёт
  `craft_cloud::Entry` без смены JSON job'а, `Answer` — `Result<Entry, Fault>`
  и оба списка ADR-0009; `409`/`Fault::Conflict` сохраняет байты для копии,
  отказ — `Fault::Refused`, сохранение — `Event::Saved`; `SaveQueue` берёт
  `expectedVersion` из `Entry::etag`; `notSaved`/`unsupported` остаются в
  каждом ответе.
- Публикация — у хоста (кабинет), адаптер отдаёт `Publication`/`Answer`; кнопки
  commit в приложении нет, потому что файл принадлежит кабинету.
- Браузер: Save с `?cabinet=` шлёт `Publication` (fileId `plan.dxf`,
  version 1, 18699 байт) в макет кабинета; байты — DXF с
  SECTION/ENTITIES/LINE. Инкремент 39 (§5.53): документ остаётся
  несохранённым, пока кабинет не ответил; `200`/`201` подтверждает снимок, а
  etag становится `expectedVersion` следующего job; обрыв соединения оставляет
  тот же job и повторяет его; `Conflict`/`Refused` оставляют документ
  несохранённым (конфликт скачивает копию), следующий Save публикует.

## 8. Есть предупреждение о неподдерживаемых сущностях — ✅

- `crates/doc/src/unsupported.rs`: `Unsupported { types, proxies, records, notes }`,
  `Drawing::unsupported()/message()/lines()`; список выводится из модели, поэтому
  учитывает и применённый change set.
- Комната и реплика: `Room::unsupported()`, `LiveRelay::unsupported()`,
  `LiveRoom::unsupported()`.
- Commit: `CommitPlan.unsupported` + `warning()`; `may_publish` не меняется —
  DXF пишет сырые записи обратно; в `Answer` инкремента 41 (`craft-cloud`,
  §5.62) списки `notSaved`/`unsupported` остаются в каждом ответе.
- Тесты: `doc` +3; `collab-commit/tests/it/unsupported.rs::a_commit_reports_the_objects_cadcraft_does_not_model_without_refusing_the_file`
  (фикстура с `ACAD_PROXY_ENTITY`); `ui-egui/src/collab.rs::a_join_names_the_objects_cadcraft_does_not_model`.
- UI: строка в статусе на join/resume/resync и строки в окне Participants;
  права (`can_edit`) не меняются.

## 9. Одиночный режим не сломан; фича за флагом — ✅

- `apps/cadcraft/Cargo.toml`: `default = []`, `collab = [...]`;
  `crates/ui-egui/Cargo.toml` — то же. Без флага код коллаборации не компилируется
  в приложение.
- Даже с флагом без `CADCRAFT_LIVE_ROOM`/`CADCRAFT_LIVE_URL`
  `live::config_from_env` возвращает `None` (`apps/cadcraft/src/live.rs`) —
  редактор остаётся одиночным; `Collab::disabled()` не имеет ни драйвера, ни
  запросов.
- Тесты: `the_feature_is_off_until_the_app_starts_a_session`,
  `stopping_a_session_returns_the_editor_to_single_user`,
  `ending_the_shared_session_returns_the_editing_rights`.
- Гейт 8/8 собирает и тестирует workspace с флагами по умолчанию (шаги `test`,
  `wasm`); одиночные тесты движка не менялись.

## 10. RFC, протокол, тесты, документация — ✅

- RFC-0020 「Live collaboration」 смержен в `storytold/craft-contrib`
  2026-11-13; ADR 0001–0010 — в `../.craft/bus/decisions/`.
- Локально: `docs/collab/adapters.md` — инвентарь шести поверхностей и
  инкрементов; `docs/collab/STATUS.md` §5.1–§5.77 — состояние и замеры; этот
  файл — трассировка приёмки.
- Тесты на голове: гейт 8/8 (§5.76, nextest 7816 passed, 24 skipped на
  `184fa5af`); `collab` unit, `collab-server`/`collab-client`/`collab-commit`
  integration, `ui-egui` unit; инкременты 40–41 добавили `collab-client`
  `text.rs` +2 и `room.rs` +3, `ui-egui/collab_text` 6, `collab-commit` unit 17
  и `tests/it/publication.rs` 4 (§5.61–§5.62).
- Примечание: `docs/collab/rfc.md` был локальной копией до мержа RFC в
  `craft-contrib` и в ветке отсутствует; канонический текст — внешний. Это не
  блокирует критерий, но локальный указатель можно добавить отдельным docs-шагом.

## 11. PR в `storytold/cadcraft` — ✅

- `gh pr view 3937`: `OPEN`, `MERGEABLE`, `CHANGES_REQUESTED` (2ez4gcx),
  `headRefOid` — docs-коммит `960dd501` (этот docs-коммит) поверх кодовой
  головы `184fa5af`, база `main`, `origin/main` `77c3a2e4`, behind 0,
  `merge-tree` rc=0; заголовок «feat(collab): realtime collaborative editing
  for drawings»; тело сверено с `../PR-CHECKLIST.md`.
- Единственный must-fix ревью — `.github` ветки = main; ни один не-merge
  коммит ветки `.github` не трогает (он равен форк-голове `f66d570d`, набор
  workflow — из базы; пункт `fork-workflow-scope-cadcraft`), пуш в форк
  отклонён workflow scope (§5.68). Восстановление к main парковано:
  `cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24; локальные коммиты `9200ee64`/`68b52e06`/`3f3389fc` —
  `backup/restore-github-*` и `.craft/artifacts/cadcraft/20261221/`.
- #4091 (каскад `RENAME`) — отдельный upstream-остаток, `MERGEABLE` /
  `CHANGES_REQUESTED`, голова `2698196a` (гейт 7/7, 7536 passed, §5.76),
  `.github` = форк-голова `3a31e0dc`; #3935 (house rules) — `MERGED`
  2026-12-19 (`be81e900`); нерезолвнутых тредов на #3937/#4091 — 0.
  Пины: `craft-live`/`craft-crdt`/`craft-live-relay` — `storytold/craft-libs`
  `83724dbd`, `craft-cloud`/`craft-cloud-ui` — `85856141`; re-pin ждёт мержа
  `craft-libs` #8139/#8201/#345/#8547.
- Истина — `collab/integration` в форке `copoka/cadcraft` (ADR-0027 §3); мерж
  мейнтейнером — внешнее действие, не на критическом пути, PR держится «под клик».

## Следующий шаг

Критериев `TASK.md` 11/11 ✅: браузерная половина и приёмка в Chromium
(инкремент 37, §5.51), кадр снапшота в wire (инкремент 38, §5.52), ответ
кабинета на commit страницы (инкремент 39, §5.53), `Texts` для `TEXT`/`ATTDEF`
(инкремент 40, §5.61), словарь кабинета на `craft-cloud` (инкремент 41,
§5.62).

Статус на 2026-12-22: `origin/main` `77c3a2e4`, behind — 0, `merge-tree` rc=0;
`#3937` `MERGEABLE`/`CHANGES_REQUESTED` на `184fa5af`/docs `960dd501`
(+ этот коммит), `#4091` `MERGEABLE`/`CHANGES_REQUESTED` на `2698196a`,
`#3935` `MERGED` 2026-12-19, нерезолвнутых тредов 0; гейты 8/8 (7816 passed)
и 7/7 (7536 passed) (§5.76).

Внешние ожидания: `storytold/craft-libs` #8139/#8201/#345/#8547 OPEN —
переезд пинов `craft-live`/`craft-crdt`/`craft-live-relay` (`83724dbd`) ждёт
их мержа; approve/мерж #3937/#4091 — мейнтейнер; `.github` = main парковано
(`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
2026-12-24). Следующий шаг по RFC-0020 — новый инкремент из очереди и дрейф
`main` merge-коммитом (ADR-0021 §2).
