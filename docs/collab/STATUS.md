# CADCraft — состояние проекта

Раздел 5 — хронология (новое сверху). Один датированный раздел на проход, ≤30 строк.

## 5.2 — 2026-12-07 — ревью #3937: свойства записей, переносы, layer-merge, moves

- Закрыты шесть открытых находок CodeRabbit по `diff`/`apply`; четыре уже
  исправленные отвечены и разрешены (включая `try_doc`, `CLAYER`, `space`).
- `Change::RecordUpdate` — правка свойств Layer/Layout без пересоздания: цвет,
  frozen, page setup, tab order. Переименование и правка свойств одной записи —
  два изменения, сначала `TableRename`/`LayoutRename`.
- `diff_all` упорядочивает поток под `apply`: создания, переименования и правки
  → entity-изменения → каскадные удаления. Survivor `laymrg` переезжает раньше
  `TableDelete(TEMP)`; перенос `chspace` удаляет старую копию раньше создания
  (один handle в двух пространствах).
- Новый макет (undo удаления) шлёт свои объекты в порядке отрисовки.
- `moves` переписан на симуляцию порядка (`OrderSim`, двусвязный список):
  позиции ставятся снизу вверх по финальному порядку, сущность едет за
  сдвинувшимся соседом, созданная — за финальным якорем. Линейно по n.
- +9 conformance-тестов: свойства слоя/макета, rename+правка, layer-merge
  survivor, cross-space в обе стороны, возврат макета с объектами, move за
  соседом, созданная сущность за финальным якорем.
- Второй круг того же ревью, `3a30e6a3`: пробел версии не гаснет от
  запоздавшей младшей версии (только `resync`); `Connecting` сходится на
  повторном ответе; `needs_snapshot` = poisoned, не зависит от линии; commit
  пишет `state().drawing()` — host чертежа при открытом Block Editor; имя слоя
  сохраняет пробелы, валидация по `trim`; +5 тестов.
- Коммиты `c11c13d0`, `3a30e6a3`; голова — `git log -1`. 22 треда, 0
  открытых. `.github` не менялся.
- Гейты не прогонялись: `agents` — `Permission denied` (ключ и пароль).
  Пункт очереди: `cargo test` трёх крейтов, `ui-egui --features collab`,
  `xtask ci`; зелёным не считается.

## 5.1 — 2026-12-07 — адаптер RFC-0020: ядро, commit, драйвер, транспортный шов

- Ветка `feat/collab-adapter-cadcraft` от `1ed59388` (PR #3937): `1872ea48`
  — ядро `crates/collab` (L2) и `crates/collab-commit` (L5) с `adapters.md`,
  14 conformance-тестов; `513ac80d` — драйвер `crates/collab-client` (L3),
  feature `collab` в `cadcraft-ui-egui` и apps, 8 тестов, шаг `xtask ci`.
- `513ac80d`: `Driver` держит версии, outbox непрозрачных id, `Gap`→resync,
  `Repeated`, `Rejected`, `Poisoned`; приём — `(version, &[Change])`, не
  байты. Слова кабинета `synced`/`pending`/`offline`/`error`, feature off.
- Инкремент 3: `Transport` (`send`, `deliver`, `take`), `Loopback` — оба конца
  линии в процессе (`requests`/`answer`, `close`/`reopen`), `Session` —
  `submit`/`poll`/`refuse`/`reconnect`/`resync`, повтор outbox по порядку,
  снапшот после gap и `Poisoned`. Wire и сокет не входят: сокет — `impl
  Transport`.
- Ревью CodeRabbit: починены 9 находок — `collab-commit` звал несуществующий
  `Session::try_doc` (теперь `doc()`), gap не гаснет при пустом outbox и не
  прячет `Offline`, пустое имя слоя отклоняется, `OpContext::space` с
  `#[serde(default)]`, порядок таблиц из чертежа, tombstone при удалении
  невиданной записи, локальный `CLAYER` при удалённом удалении слоя,
  сохранённый UCS макета; +8 тестов.
- Коммиты: `f95fac86` (шов), `b5800030` (docs), затем ревью-правки; голова —
  `git log -1`.
- Дрейф `origin/main` `9b787dab`: merge-tree rc 0; база PR `1ed59388`, потому
  что пуш от текущего main форк отклоняет без scope `workflow`.
- Гейты не прогонялись: `agents` — `Permission denied` (ключ и пароль).
  `cargo test` трёх крейтов, `ui-egui --features collab`, `xtask ci` — пункт
  очереди; зелёным не считается. `.github` не менялся.

## Next session

1. Гейты на хосте `agents` на голове ветки: тесты трёх крейтов и
   `ui-egui --features collab`, затем `cargo xtask ci`. Хост чинится
   (build-host-credentials), зелёным до прогона не считается.
2. `impl Transport` для сокета и host-bridge — только реализация трейта,
   драйвер и сессия не меняются.
3. Маппинг кабинета на `craft_cloud` (`Entry::etag`/`writable`,
   `Event::Saved`, `Fault::Conflict`), затем `Room`/`net` из
   `collab/2938-threads`.
4. Следующий инкремент ядра по `adapters.md` §4: переменные header и активный
   layout (сейчас вне change set), затем типы линий/стили — отдельными PR с
   conformance-тестами.
5. impl общих session/presence трейтов — когда появится контрактный PR
   RFC-0020; `Texts` — после вердикта по `craft-crdt` #345.
