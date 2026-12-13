# Приёмка CADCraft — трассировка критериев TASK.md

- Дата: 2026-12-13.
- Кодовая голова: `feat/collab-adapter-cadcraft` = `f2568742` (инкремент 33 —
  `86deeb50`); truth `collab/integration` = `2fb0468b` (docs-only поверх
  `f2568742`). PR #3937 `OPEN`, `MERGEABLE`, база `main`, голова `f2568742`.
- Гейт: `cargo xtask ci` на `agents` — 8/8 на `86deeb50` (STATUS §5.39):
  fmt, clippy, test, collab, i18n, assets, layers, wasm.
- Обозначения: ✅ — критерий закрыт и есть исполняемое доказательство;
  ◐ — закрыт частично, дыра записана и назначен следующий инкремент.

## Сводка

| # | Критерий (TASK.md:112–122) | Итог | Главное доказательство |
|---|---|---|---|
| 1 | Два и более клиента одновременно редактируют один чертёж | ✅ | `collab-client/tests/it/live.rs::two_clients_converge_through_the_contract`; `collab-server/tests/it/main.rs::two_sessions_converge_through_one_room` |
| 2 | Курсоры/выделения/участники видны | ◐ | участники — `ui-egui/src/collab.rs` (окно Participants); курсор не публикуется, выделения нет — см. §2 |
| 3 | Сущности, слои и блоки сходятся без потерь | ✅ | `crates/collab/src/tests.rs`, `collab-client/tests/it/room.rs`, `collab-server/tests/it/big.rs` (12 000 линий) |
| 4 | Reconnect работает | ✅ | `collab-client/tests/it/main.rs::a_closed_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order`; `room.rs::a_reconnect_resumes_the_session_and_keeps_the_lock` |
| 5 | Undo/redo на пользователя | ◐ | одиночный undo — `engine/tests/undo_control.rs`; в общей сессии история чистится — см. §5 |
| 6 | Viewer не может редактировать | ✅ | сервер, клиент и UI гейтят; см. §6 |
| 7 | Commit создаёт новую версию, исходная сохраняется | ✅ | `collab-commit` `plan`/`Publication`/`Answer`; `a_room_commit_opens_in_a_third_party_reader` |
| 8 | Есть предупреждение о неподдерживаемых сущностях | ✅ | `doc/src/unsupported.rs`; `collab-commit/tests/it/unsupported.rs`; окно Participants |
| 9 | Одиночный режим не сломан; фича за флагом | ✅ | `default = []` в `apps/cadcraft` и `ui-egui`; `Collab::disabled`; см. §9 |
| 10 | RFC, протокол, тесты, документация | ✅ | RFC-0020 в `storytold/craft-contrib`; ADR 0001–0010; `adapters.md`; `STATUS.md`; 8/8 |
| 11 | PR в `storytold/cadcraft` | ✅ | #3937 `OPEN/MERGEABLE`, голова `f2568742` |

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

## 2. Курсоры/выделения/участники видны — ◐

Закрыто: участники видны в окне `Participants` (`crates/ui-egui/src/collab.rs`,
строки 555–585): имя, роль, пространство, слой и, если пришёл, курсор.
Presence — latest-wins, TTL 30 с: `collab-server/tests/it/main.rs::the_host_stamps_actor_window_and_role_on_presence`,
`presence_is_fanned_out_to_the_other_windows`; `collab-client/tests/it/room.rs::presence_travels_between_rooms`,
`live.rs::presence_is_latest_wins_and_leaves_the_session_alone`.

Дыра:

- `CadApp::live_tick` всегда публикует `publish_place(&space, &layer, None)`
  (`crates/ui-egui/src/lib.rs:1439`), поэтому координата курсора с канвы в
  presence не попадает; окно показывает только вкладку и слой.
- `Place` (`crates/ui-egui/src/collab.rs:156–163`) не несёт выделения, и
  отдельного presence-канала для него нет. На канве курсоры/выделения не
  рисуются.

Следующий инкремент 35 (ниже).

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

## 5. Undo/redo на пользователя — ◐

- Одиночный режим: undo/redo движка работают и покрыты
  `crates/engine/tests/undo_control.rs`, `undo_layout_tab.rs`, `dview.rs` и др.
- В общей сессии истории нет: `DocState::adopt_live`
  (`crates/engine/src/doc_state.rs:146–158`) очищает `undo`/`redo`;
  `CadApp::live_tick` зовёт `adopt_live_drawing` каждый раз, когда
  `Tick.applied` = `Some` (`crates/ui-egui/src/lib.rs:1437–1450`);
  `LiveRoom::tick` возвращает `Some(реплика)` и после догона чужого хвоста, и
  после собственного `submit` (`crates/collab-client/src/room.rs:288–327`).
  Поэтому после первой же команды (или чужой правки) undo в общей сессии
  недоступен; это поведение прямо зафиксировано тестом
  `adopt_live_replaces_the_drawing_and_drops_the_old_history`.
- Это не «undo у всех общий»: история именно теряется. Критерий не закрыт.

Следующий инкремент 34 (ниже).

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

## 7. Commit создаёт новую версию, исходная сохраняется — ✅

- `collab-commit/src/lib.rs::plan` пишет байты из авторитетного чертежа на его
  `version`; `cabinet.rs::Publication` несёт `version`, `sha256` и
  `expected_version` (etag предыдущего коммита); `Answer::Saved { etag }` — новая
  версия, `Answer::Conflict` — предыдущая остаётся, байты сохраняются как копия
  (`Answer::keeps_copy`).
- `may_publish` не публикует молча файл с потерями (`not_saved`): кабинет
  сохраняет предыдущую версию (ADR-0009).
- Конформанс: `collab-commit/tests/it/main.rs::a_room_commit_opens_in_a_third_party_reader`
  — комната на версии 2, DXF открывается в LibreOffice Draw (env-gated
  `CRAFT_SOFFICE=1`); unit-тесты `cabinet.rs` — первый коммит без precondition и
  конфликт; `collab-server/tests/it/main.rs::every_committed_version_is_journaled_once`.
- Публикация — у хоста (кабинет), адаптер отдаёт `Publication`/`Answer`; кнопки
  commit в приложении нет, потому что файл принадлежит кабинету.

## 8. Есть предупреждение о неподдерживаемых сущностях — ✅

- `crates/doc/src/unsupported.rs`: `Unsupported { types, proxies, records, notes }`,
  `Drawing::unsupported()/message()/lines()`; список выводится из модели, поэтому
  учитывает и применённый change set.
- Комната и реплика: `Room::unsupported()`, `LiveRelay::unsupported()`,
  `LiveRoom::unsupported()`.
- Commit: `CommitPlan.unsupported` + `warning()`; `may_publish` не меняется —
  DXF пишет сырые записи обратно.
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
  инкрементов; `docs/collab/STATUS.md` §5.1–§5.40 — состояние и замеры; этот
  файл — трассировка приёмки.
- Тесты на голове: `collab` 73 unit; `collab-server` 54 integration;
  `collab-client` 62 integration; `collab-commit` 2 integration + unit;
  `ui-egui` 20 unit (`collab` + `collab_text`); плюс 8 шагов гейта.
- Примечание: `docs/collab/rfc.md` был локальной копией до мержа RFC в
  `craft-contrib` и в ветке отсутствует; канонический текст — внешний. Это не
  блокирует критерий, но локальный указатель можно добавить отдельным docs-шагом.

## 11. PR в `storytold/cadcraft` — ✅

- `gh pr view 3937`: `OPEN`, `MERGEABLE`, `headRefOid = f2568742`, база `main`,
  заголовок «collab: the RFC-0020 adapter core, commit plan, client driver and
  conformance suite».
- #4091 (каскад `RENAME`) — отдельный upstream-остаток, не трогался; пин
  `bd573ed6`/`269f4327` не менялся.
- Истина — `collab/integration` в форке `copoka/cadcraft` (ADR-0027 §3); мерж
  мейнтейнером — внешнее действие, не на критическом пути, PR держится «под клик».

## Дыры и следующие инкременты

### Инкремент 34 — per-user undo в общей сессии

- Не сбрасывать локальную историю на собственную публикацию: `Tick` не должен
  требовать `adopt_live` для чертежа, который уже показан; собственный submit
  возвращает версию, а не замену документа.
- Чужой change set применять без записи undo-шага и не терять историю этого
  пользователя: либо применять дельту к текущему документу, либо хранить
  per-user стек change set'ов (forward/inverse) и при undo отправлять inverse
  под scope-lock.
- Тесты: Ann рисует линию → tick публикует → Ann Undo удаляет её, Bob видит
  удаление; правка Bob не ломает undo Ann; undo после чужой правки; viewer
  получает отказ; join/resync — единственные места, где история сбрасывается.

### Инкремент 35 — курсоры и выделения

- Публиковать курсор с канвы (`Some([x, y])`) вместо `None` в
  `CadApp::live_tick`; обновлять не чаще presence-такта.
- Добавить в `Place` выделение (пространство + handles или рамка) и рисовать
  курсор/выделение участника на канве, а не только строкой в окне Participants.
- Тесты: два клиента видят курсор и выделение друг друга; выделение исчезает по
  leave/TTL; viewer тоже видит, но не пишет; выделение не двигает версию.
