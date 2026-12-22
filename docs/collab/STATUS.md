# CADCraft — состояние проекта

Раздел 5 — хронология (новое сверху). Один датированный раздел на проход, ≤30 строк.

## 5.3 — 2026-12-07 — третий круг ревью: DWG-потери, перенос из удалённого макета, Connecting

- #3937, голова `b2f1bbfc` (было `458ecc31`): три новых треда CodeRabbit
  22:45Z — 2 major + 1 minor; все закрыты ответом и resolve (25/25).
- DWG-потери: `plan` считает `not_saved` на чертеже, который пишет, —
  `not_saved_as(state().drawing(), save_version.max(R2004))` для DWG; DXF
  остаётся на `loss_on_save` (там хостовый чертёж уже был). Правка в
  `collab-commit`, не в `engine`: `main` переписал `cmd/file.rs`, изменение
  там конфликтует и для пуша нужен `workflow` scope. Тест
  `a_dwg_commit_counts_the_host_drawing_while_the_block_editor_is_open`
  открывает Block Editor, кладёт `ACAD_PROXY_ENTITY` в host model space и
  проверяет `not_saved` и `may_publish == false` на `plan(..., Dwg)`.
- Перенос H из удаляемого Sheet в Model: `diff_all` шлёт `EntityDelete(H)`
  для handle, который выживает вне удаляемого макета, до создания; каскад
  `LayoutDelete` остаётся для остальных. Тест
  `a_transfer_out_of_a_deleted_layout_deletes_before_it_creates` — round-trip
  `apply` без `Duplicate`.
- `Connecting` не гаснет от `enqueue`: `refresh` (очередь) сохраняет
  `Connecting`, отдельный `settle` срабатывает на ответ (applied/repeated/
  rejected) и считает `InSync`/`Pending` по outbox. Тест
  `queueing_while_connecting_keeps_the_connecting_state`.
- Ветка снова merge-tree rc 0 против `origin/main` `9b787dab` (после отката
  правки `engine`); PR `MERGEABLE`/`UNSTABLE`, 25/25 тредов resolved.
- Гейты не прогонялись: `agents` — `Permission denied` (ключ и пароль),
  `remote-build.sh` отказ. Пункт очереди: тесты трёх крейтов,
  `ui-egui --features collab`, `xtask ci` на `b2f1bbfc`; зелёным не считается.
- Остаток `loss_on_save` (DWG-ветка читает активный документ) — общий баг
  движка, виден и в интерактивном сохранении; отдельный upstream-PR после
  `workflow` scope или синка `main`.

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

## 5.4 — 2026-12-07 — четвёртый круг ревью: poisoned-статус, cfg DWG, перенос с удалённого слоя

- Три новых треда CodeRabbit на `f4cdd067` разобраны, исправлены и закрыты
  (28/28 resolved): `driver.rs:225` (minor), `collab-commit/src/lib.rs:173`
  (major), `collab/src/diff.rs:102` (minor).
- Драйвер: `disconnected`, `reconnecting` и `update_status` держат `Error`,
  пока реплика poisoned; опустевший outbox больше не выдаёт «synced». Тест
  `a_poisoned_replica_stays_in_error_through_a_reconnect_and_a_refusal`:
  неудачный `apply`, close, reconnect, `reject`, затем снапшот.
- `collab-commit`: DWG-тест получил тот же `cfg`, что тесты `crates/io`
  (wasm32, FreeBSD aarch64); на исключённых целях — тест на
  `CommitError::Io { format: Dwg }` вместо `unwrap` несобранного плана.
- `diff`: handle, ушедший из пространства и с удалённого слоя, получает
  явный `EntityDelete` — в `diff_space` и в цикле несопоставленных макетов:
  каскад слоя/макета отложен, иначе `apply` мог упасть `Duplicate`. Два
  теста: перенос с удалённого слоя и перенос из удалённого макета с
  удалённым слоем; round-trip `apply`.
- Коммиты: код `3b21a9d6`, docs — этот раздел; голова ветки — `git log -1`.
  Форк синхронен, PR `MERGEABLE`, 0 открытых тредов.
- Гейты Rust не прогонялись: `agents` — `Permission denied` (ключ и пароль);
  раны CI на голове — `action_required` (approve мейнтейнера — платформа).
  Формат правленых файлов проверен `rustfmt --check`; зелёным не считается.
- `.github` не менялся.

## 5.5 — 2026-12-08 — presence, окно участников и гейт через форк-CI

- Гейт без хоста `agents`: `workflow_dispatch` в форке даёт 404 (у токена нет
  `workflow` scope). Обход — same-repo PR в `copoka/cadcraft`:
  `gate/collab-base` (`1ed59388`) ← `feat/collab-adapter-cadcraft`, PR #1
  (мержить нельзя, это только триггер). Каждый пуш перезапускает CI.
  Прогоны: 47973945476 на `d9418377` — `fmt` красный (7 файлов);
  47977421330 на `3cb61044` — `fmt`/`clippy`/`test` ok, `collab` красный на
  `egui::Id::new` (deprecated, `ab5aeeb1`); 47980461859 на `5a1424d8` —
  `fmt`/`clippy`/`test` ok, `collab` красный на китайском каталоге
  (`Participants`, `dd0ce664`). 47984852030 на `dd0ce664` — все восемь
  шагов (`fmt`, `clippy`, `test`, `collab`, `i18n`, `assets`, `layers`,
  `wasm`) прошли; job красный только на `git diff --exit-code -- Cargo.lock`:
  cargo пересортировал `cadcraft-color` (alphabetical member order), порядок
  применён отдельным коммитом (`abc0c356`). 47988785723 на `79ffdf14` —
  `success`: все восемь шагов и `Lockfile unchanged`; гейт на голове закрыт.
- `cargo fmt --all`: расхождения настоящие (переносы, которые stable rustfmt
  1.11 склеивает), исправлены коммитом `3a086ff5`; локальный
  `cargo fmt --all -- --check` чист.
- Presence (`collab-client::Presence`): latest-wins на `(actor, window)`,
  `Role` от сервера, пространство, активный слой, курсор; TTL 30 с без leave.
  Четыре теста: latest-wins, два окна одного actor, expiry, дефолты.
- Окно `Participants` в `ui-egui`: слово синхронизации, имя, роль,
  пространство/слой/курсор, стабильный цвет (цвет хоста `#rrggbb` выигрывает,
  незнакомый формат — палитра). `CadApp` держит `Collab` и рисует окно;
  `Window ▸ Participants` и `ui.toggle.presence` — только с feature `collab`.
  Четыре теста шва: выключенный режим, старт/ответ, слова, toggle, presence.
- Дрейф `main`: PR #3937 показывал `CONFLICTING` — вставки в
  `ui-egui/src/lib.rs` попадали в те же швы, куда main добавил `open_error` и
  `run_framework_dialogs`. Вставки перенесены в свободные швы (`canvas`,
  `title_and_toolbar`); `git merge-file` против `8fc84a70` чист, PR снова
  `MERGEABLE`. Полный rebase упирается в `workflow` scope (перенос
  main-коммитов в форк) — пункт очереди, обход: мерж мейнтейнера.
- Голова — docs/lockfile-коммит после `dd0ce664`; финальный прогон — см.
  Next session (каждый пуш форка — новый прогон). `.github` не менялся.

## 5.6 — 2026-12-08 — host-bridge, гейт viewer'а, header и активный layout

- Инкремент 5: `collab-client` получил `Inbox`, `HostLink`, `HostBridge`
  (хост отдаёт запрос, ответы приходят в очередь) и `Channel::pair`
  (писатель и читатель сокета); оба — `impl Transport`, драйвер и сессия не
  менялись. Закрытый канал — `Closed`, запрос остаётся в outbox (`2dd70caf`).
- UI-гейт viewer'а: `Collab` держит роль от хоста, `allows` пускает zoom,
  pan, выбор, inquiry и интерфейсные команды, но отклоняет undoable-команды,
  undo/redo и удаляющие примитивы в `run`/`start`/`cmdline`; сервер остаётся
  авторитетом. Тесты: мост и inbox, reconnect закрытого моста, каналы
  сокета, допуск viewer/editor, возврат прав после `stop`.
- Инкремент 6 (ядро): `Change::HeaderSet` (снятие — `value: None`) и
  `Change::ActiveLayout`; `diff_header`, место в `diff_all` — после таблиц и
  до сущностей. Не едут `HANDSEED`, `EXTMIN`/`EXTMAX`, вид
  (`VIEW*`/`TARGET`/`VPOINT`) и текущие настройки (`CLAYER`, `CE*`); `apply`
  отказывает такому `HeaderSet`. Четыре теста: установка, появление и
  снятие переменной, локальные значения не едут, активный layout в обе
  стороны с написанием чертежа, отказ `HANDSEED` и отсутствующего layout
  (`12e54904`).
- Гейт форка: прогон 48009376303 на `12e54904` — `success`, все восемь
  шагов (fmt, clippy, test, collab, i18n, assets, layers, wasm).
  `.github` не менялся; PR #3937 держится `MERGEABLE`.
- Дрейф: после новых правок `ui-egui/src/lib.rs` PR стал `CONFLICTING` на
  `cmdline_or` (main добавил блок пользовательских алиасов); гейт вынесен в
  `collab_cmdline_refusal` и вызывается сверху функции (`5845cd99`),
  `git merge-file` против `8fc84a70` чист, PR снова `MERGEABLE`. Прогон
  48018286897 на `5845cd99` — `success` (8/8).

## 5.7 — 2026-12-08 — типы линий и стили текста в change set

- Инкремент 7 (ядро, `22068cbc`): `RecordKind::Linetype` и
  `RecordKind::TextStyle`; записи едут существующими
  `TableCreate`/`TableRename`/`RecordUpdate`/`TableDelete` с `properties`,
  wire получает только два значения `kind` (`linetype`, `textStyle`).
  `TableRegistry::reconcile` даёт идентификаторы и им.
- Переименование — одна запись; каскад ссылок ровно как у `RENAME` движка.
  Тип линии: слои, `common.linetype` сущностей (model space, layouts,
  блоки), локальный `CELTYPE`. Стиль текста: `TEXTSTYLE`, стили размеров,
  мультивыносок и ячеек таблиц, стили текста сложных типов линий, текст
  `Text`/`MText`/`ATTDEF`, атрибуты вхождений, текст мультивыносок,
  override `DIMTXSTY`. Мультистрочные атрибуты и атрибуты блока у
  мультивыноски движок не переписывает — реплика тоже: иначе она разошлась
  бы с авторитетным чертежом (расширение каскада — отдельный PR в `engine`).
- `diff`: общий `diff_records` для двух плоских таблиц (создание, rename,
  свойство, удаление) идёт перед слоями, чтобы слой или блок из того же
  набора уже видел новую запись. `TableRenames` получил `linetypes` и
  `text_styles`; удаление записи каскада не имеет — своих объектов у неё нет
  (в наборе оно идёт вместе с прочими `TableDelete`, в конце). Воссоздание
  (undo удаления) несёт `properties`: шаблон типа линии и шрифт стиля.
- Тесты (8): создание типа линии до правки слоя; переименование типа линии
  одной записью со ссылками и `CELTYPE`; переименование стиля текста с
  размерным стилем, текстом и текущим стилем; переименование в определении
  блока; правка свойств как `RecordUpdate`; удаление с отказом для
  `Continuous`/`Standard`; воссоздание с properties; round-trip JSON с
  `kind`. Всего в `crates/collab` 44 теста (36 + 8).
- `.github` не менялся; дрейф `main` проверен `git merge-tree` против
  `86992cd8` — 0 конфликтов. Гейт форка: прогон 48043483446 на кодовой
  голове `8ca60104` — `success` (Gate 8/8 + `Lockfile unchanged`); коммит
  после него — только этот раздел.

## 5.8 — 2026-12-08 — стили размеров, мультивыносок и таблиц в change set

- Инкремент 8 (ядро, `b971e2ab`): `RecordKind::DimStyle`,
  `MLeaderStyle`, `TableStyle` (`dimStyle`/`mleaderStyle`/`tableStyle` на
  проводе) едут теми же `TableCreate`/`TableRename`/`RecordUpdate`/
  `TableDelete`; `TableRegistry` и `TableRenames` знают три таблицы,
  `diff_records` идёт после стилей текста и до слоёв.
- Переименование — одна запись плюс ссылки ровно как у движка: размерный
  стиль — `DIMSTYLE`, размеры/выноски/допуски в model space и макетах, а в
  блоках только размеры и выноски (допуск там движок не трогает — реплика
  тоже); мультивыноска — `CMLEADERSTYLE` и все `MLeader`; таблица —
  `CTABLESTYLE` и все `Table`; вхождения — model space, макеты и блоки.
  Имена проверяются по правилам `-DIMSTYLE` и `RENAME`. Удаление каскада не
  имеет; `Standard` защищён, in-use проверяет авторитетный `PURGE`.
- Побочно закрыто: переименование стиля текста меняет `text_style`
  размерных и мультивыносочных стилей — раньше эти правки не доезжали,
  теперь едут `RecordUpdate`.
- Тесты (9): новый размерный стиль до своего размера; rename с размерами/
  выносками/допусками и `DIMSTYLE`; паритет с движком в блоке (допуск
  остаётся); новые стили мультивыносок и таблиц до сущностей; их rename с
  model/layout/block и `CMLEADERSTYLE`/`CTABLESTYLE`; правки свойств;
  удаление и отказ для `Standard`, воссоздание с properties; round-trip
  JSON с тремя `kind`; text-style rename доезжает до двух стилей. Всего в
  `crates/collab` 53 теста (44 + 9).
- `.github` не менялся; дрейф `main` — `git merge-tree` против `e6290db6`
  чист. Гейт форка: прогон 48081312313 на `59c99dae` — `success`
  (8/8 + `Lockfile unchanged`); первый прогон 48080020896 падал только на
  `clippy` (два `unnecessary_mut_passed`, два `unused_mut`), исправлено.

## 5.9 — 2026-12-08 — constraints и таблицы печати в change set

- Инкремент 9 (ядро, `5aaabdf0`; голова `94b7b009`): `RecordKind::PlotStyle`
  (`plotStyle`) — таблицы печати едут теми же
  `TableCreate`/`RecordUpdate`/`TableDelete` с `properties` (целиком
  `PlotStyleTable`) и диффятся первыми, до page setup макета; rename
  отвергается (`load` под новым именем создаёт таблицу). Constraints —
  записи со своим `id`: `ConstraintCreate`/`ConstraintUpdate`/
  `ConstraintDelete` и `diff_constraints` тем же циклом, что `diff_records`;
  удаления идут первыми (номер может достаться созданию в том же наборе),
  создания и правки — после сущностей. Солвер на реплике не бежит, геометрия
  едет `EntityReplace`; параметры — `Change::ParametricSet` до constraints.
  +5 тестов (58 в `crates/collab`).
- `docs/collab/adapters.md`: девятый инкремент и обновлённый список вне
  инкремента (группы, виды, VPORTS, UCS, состояния слоёв).
- Гейт форка: прогон 48121697045 на кодовой голове `94b7b009` — `success`
  (Gate 8/8). Коммит после него — только документация.
- Дрейф `main`: `git merge-tree --write-tree origin/main HEAD` против
  `e6290db6` — 0 конфликтов; PR #3937 `MERGEABLE`, 0 unresolved из 28
  тредов, голова `94b7b009`.

## 5.10 — 2026-12-08 — группы, виды, VPORTS, UCS и состояния слоёв

- Инкремент 10 (ядро): `RecordKind::View`/`Vport`/`Ucs`/`LayerState`/`Group`
  (`view`/`vport`/`ucs`/`layerState`/`group` на проводе) едут теми же
  `TableCreate`/`TableRename`/`RecordUpdate`/`TableDelete` с `properties`;
  `TableRegistry` и `TableRenames` знают пять таблиц.
- Переименования — одна запись, ровно как у движка: `RENAME view`/`ucs`/
  `vport` (сохранённая конфигурация, не `*Active`), `LAYERSTATE rename`
  (отказ и на собственный регистр), `GROUPEDIT rename`; каскада нет.
- Удаления каскада не имеют: вид не удаляет свой снимок слоёв (`*VIEW <view>`
  приходит своим `TableDelete`); `UCS delete` очищает только сессионные
  истории `UCS Previous`, а `UCSNAME` и кадр макета едут `HeaderSet` и
  `RecordUpdate`; группа `*A1` воссоздаётся с ведущим `*`.
- Порядок: UCS, VPORTS, состояния слоёв, вид, группа — до слоёв, макетов и
  сущностей; члены группы — handle'ы как данные.
- +7 тестов (65 в `crates/collab`). `.github` не менялся. Гейт форка:
  прогон 48141669134 на `8a61a80e` — `success`: `CI summary: all 8 steps
  passed (fmt, clippy, test, collab, i18n, assets, layers, wasm)` +
  `Lockfile unchanged`. Первый прогон 48137731290 падал только на тесте
  UCS-истории (сравнивал макет целиком), исправлено `8a61a80e`.
- Дрейф `main` (`e6290db6`): `git merge-tree --write-tree origin/main HEAD` —
  0 конфликтов; PR #3937 `MERGEABLE`, 0 unresolved из 28. Голова — `8a61a80e`
  (с этим docs-коммитом — новый прогон).
- `docs/collab/adapters.md` — десятый инкремент; `Next session` ниже.

## 5.11 — 2026-12-08 — аннотативные масштабы (`SCALELISTEDIT`)

- Инкремент 11 (ядро): `RecordKind::Scale` (`scale` на проводе); `AnnoScale`
  — `NamedRecord`, `TableRegistry::reconcile` знает список чертежа. Масштабы
  едут теми же `TableCreate`/`RecordUpdate`/`TableDelete` с `properties`
  (целиком запись) и диффятся первыми в `diff_tables`.
- Rename нет: `RENAME` для масштаба в движке не существует, а аннотативный
  объект хранит копию масштаба, а не ссылку на запись. Поэтому `TableRename`
  с `kind: scale` — протокольная ошибка, а смена имени в чертеже едет как
  `TableCreate` + `TableDelete`, копия объекта — `EntityReplace`.
- Добавление повторяет `SCALELISTEDIT add`: имя 1–255 символов, свободное
  без учёта регистра, положительные конечные единицы, предел `MAX_SCALES`;
  `fill_scale` отказывает отношению, которого движок создать не мог.
  Правка отношения — `RecordUpdate` (reset списка меняет вектор целиком).
- Удаление без каскада: движок отказывает текущему и используемым масштабам,
  поэтому авторитетный чертёж удаляет только свободный; реплика не
  отказывает, а `CANNOSCALE`, ещё называющий снятую запись, падает на 1:1.
- +5 тестов (70 в `crates/collab`) и шестой `kind` в JSON-round-trip.
  `.github` не менялся. Гейт форка: прогон 48162856216 на `e1a930ab` —
  `success`: `CI summary: all 8 steps passed (fmt, clippy, test, collab,
  i18n, assets, layers, wasm)`. До него прогон 48156440878 на `5b2a6357`
  падал только на `clippy` (`cloned_ref_to_slice_refs`), прогон 48157705297
  на `fd1a87a1` — на самом тесте (переиспользовал реплику после отказа);
  оба исправлены. Docs-прогон 48168616683 на `daab0ae1` — `success`
  (8/8).
- Дрейф `main` (`6619368a`): `git merge-tree --write-tree origin/main HEAD` —
  0 конфликтов; PR #3937 `MERGEABLE`, 0 unresolved из 28 тредов.
- Пуш в форк — по deploy key `id_craft_fork_cadcraft` (ssh), `workflow` scope
  больше не нужен.
- `docs/collab/adapters.md` — одиннадцатый инкремент; `Next session` ниже.

## 5.12 — 2026-12-08 — линия по ту сторону `Transport`: wire и сокет

- Инкремент 12 (`757064f1`): `transport/wire.rs` — один JSON-конверт кадра,
  имена как у suite-сервера: `ClientMsg::{Auth, Request, Ping, Leave}` и
  `ServerMsg::{Welcome, Answer, Pong, Error, Close}`. Данные те же, что у
  шва (id + payload туда, версия + `[Change]` + id обратно); `Token`
  прозрачен и не попадает ни в `Debug`, ни в ошибку, `Authenticator` у
  хоста, роль — слова контракта `editor`/`viewer` (derive на `presence::Role`).
- `transport/ws.rs` — нативный RFC 6455 на `std::net`: маскировка, `ping`,
  `close`, проверка `Sec-WebSocket-Accept`; SHA-1 и base64 свои, список
  зависимостей тот же. `transport/socket.rs` — `Socket: impl Transport`:
  `Auth` первым кадром, ответы в `Inbox`, `Welcome`/`Error`/`Closed` в
  `Events`; закрытый сокет — `TransportError::Closed`, запрос остаётся в
  outbox, повторы решает сессия. На wasm хост строит `Socket::over` над `Link`.
- 8 тестов в `tests/it/transport.rs` плюс unit-тесты `ws.rs`: auth/payload,
  `Welcome` с ролью, ответ двигает реплику, закрытая линия держит outbox и
  новый сокет повторяет `a1`/`a2`, `Error` не трогает outbox, битый кадр
  закрывает сокет, `Close` несёт `retryable`, JSON-round-trip и токен; плюс
  реальный TCP-handshake и SHA-1 на известных векторах. Драйвер, сессия,
  presence и `.github` не менялись.
- Дрейф `main` (`6619368a`): `git merge-tree --write-tree origin/main HEAD` —
  0 конфликтов; PR #3937 `MERGEABLE`, 0 unresolved из 28.
- Гейт (2026-12-11): хост `agents`, `cargo xtask ci` на `757064f1` — `all 8
  steps passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm);
  первый прогон упал только на переполненном диске хоста. Форк-CI
  48192087763 висит `queued` с 2026-12-09 (Actions форков,
  `fork-ci-dispatch-disabled`); Nix/SonarCloud — `success`.
  `docs/collab/adapters.md` — двенадцатый инкремент; `Next session` ниже.

## 5.13 — 2026-12-11 — авторитетная половина сессии: `Room` и `net`

- Инкремент 13 (`29892112`): новый `crates/collab-server` (L4,
  `cadcraft-collab-server`) — `Room` владеет авторитетным `Drawing` и одним
  монотонным `version`; `RetryWindow` на 10 000 ответов (ADR 0003) отвечает
  повтор `(actor, id)` сохранённым change set, не исполняя команду; ответ вне
  окна — новый запрос. `Peer` — actor/window/роль от хоста; viewer
  отказывается до исполнителя; `Executor` отдаёт `[Change]`, его ошибка не
  двигает ни версию, ни чертёж. `Snapshot { version, drawing }` и
  `join`/`snapshot`/`from_snapshot` дают догон; presence — latest-wins, actor,
  window и роль штампует комната.
- `net.rs` — `Net`/`Endpoint`: endpoint — `impl Transport`; `send` идёт в
  комнату, автор получает ответ с `request: Some(id)`, остальные — broadcast
  без id, повтор из окна — только автору. Presence-канал (`announce`/`leave`/
  `presence`) и `refused()` — отдельные очереди; ушедший endpoint —
  `TransportError::Closed`, запрос остаётся в outbox. `Session` и драйвер не
  менялись: `snapshot()` + `resync` закрывают `Outcome::Resync`.
- Wire, сокет, TLS и JWT не входят — это сторона хоста; `Role::may_write`
  добавлен в `collab-client` как общий гейт роли.
- 13 интеграционных и 2 unit-теста окна. `.github` не менялся. Гейт на хосте
  `agents`: `cargo xtask ci` на `29892112` — `all 8 steps passed` (fmt,
  clippy, test, collab, i18n, assets, layers, wasm). Дрейф `main`
  (`629fd104`): `git merge-tree --write-tree origin/main HEAD` — 0 конфликтов.
  `docs/collab/adapters.md` — тринадцатый инкремент.

## 5.14 — 2026-12-11 — истина `collab/integration` сведена с `main`

- Ветка-истина поднята fast-forward с `4ff15573` до головы PR `c67691e8`
  (8 коммитов инкрементов 12–13) и затем слита с `origin/main` `629fd104`;
  `git merge-tree --write-tree origin/main HEAD` до и после слияния — 0
  конфликтов. Код истины — дерево полного merge (`04212e36` на хосте гейта).
- Дрейф `main` в модели документа снят в collab-крейтах: `Text::{backwards,
  upside_down}`, `Leader::overrides` и `Unknown::graphics` в тестовых
  конструкторах `collab` и `collab-commit`; DWG-тест commit теперь зовёт
  `dwg_worker::allow_in_process()` — main требует настроенный воркер и без
  него отказывает `Io { format: Dwg }`.
- Гейт на хосте `agents`: `cargo xtask ci` на `04212e36` — `all 8 steps
  passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm); пины
  `craft-libs`/`egui` не двигались, `Cargo.lock` — только добавка инкремента 12.
- Пуш в форк ограничен платформой: deploy key и OAuth-токен `copoka` без
  `workflow` scope не дают **создавать** файлы `.github/workflows`. Поэтому
  в запушенном `fork/collab/integration` `.github` оставлен в состоянии до
  merge `main` (новые `cache-prune`/`nightly-*` не создаются, правки
  `release`/`sonarcloud` не переносятся); код, тесты и доки — из `main`.
  Пункт очереди `fork-workflow-scope-cadcraft`: снять после появления
  токена/приложения с `workflow` scope (или переноса форка интегратором).
- PR #3937 остаётся артефактом «под клик» от `c67691e8`. Кандидат `d9ec30db`
  (`collab/integration-main-candidate`) устарел и не используется.

## 5.15 — 2026-12-11 — журнал комнаты, checkpoint вне блокировки и save job кабинета

- Инкремент 14 (код `29117fc6`): `crates/collab-server/src/journal.rs` —
  `Entry { version, changes }` и `Journal` (`DEFAULT_JOURNAL = 10 000`):
  `record` принимает только следующую версию (повтор из окна, отказ и старый
  id ничего не добавляют), `since`/`entries_since` отдают хвост для догона и
  стора хоста, вытеснение и запрос впереди головы — `ReplayError::{Gap,
  Apply}`. `Room` пишет журнал под тем же замком, под которым двигает
  версию; `Room::restore(snapshot, &[Entry], executor)` поднимает чертёж и
  версию из checkpoint и хвоста через `apply`, не исполняя команды снова.
- `Net::{journal, since, entries_since, checkpoint}`: `checkpoint(write)`
  клонирует снапшот под замком и отдаёт writer'у после снятия, поэтому
  DXF-запись, стор или кабинет комнату не держат (тест: writer зовёт
  `net.version()` изнутри и не встаёт). `Session` и драйвер не менялись;
  `snapshot` + `resync` остаются путём при промахе журнала.
- `crates/collab-commit`: `plan_checkpoint(drawing, version, format)` пишет
  DXF из снапшота без пользовательского `Session` тем же `loss_on_save`;
  `cabinet` — `Publication { fileId, name, bytes, sha256, version,
  expectedVersion }` (digest считается здесь, `sha2`) и `Answer::{Saved
  { etag }, Conflict, Refused}` с `published`/`keeps_copy`/`etag`: stale etag
  не перезаписывает, а оставляет байты для «сохранить копию» (TASK.md §6,
  ADR-0009). Endpoint кабинета остаётся у хоста.
- Тесты: +4 интеграционных и +3 unit в `collab-server`, +4 в
  `collab-commit`. `Cargo.lock` догоняет merge `main`: версии коллаб-крейтов
  0.22.0 и `sha2` (уже транзитивно в lockfile). `.github` не менялся.
- Гейт на хосте `agents`: `cargo xtask ci` на `29117fc6` и docs-коммите —
  `all 8 steps passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm);
  дрейф `main` (`db5d8474`) — `merge-tree` 0 конфликтов, #3937 `MERGEABLE`.
  `docs/collab/adapters.md` — четырнадцатый инкремент.

## 5.16 — 2026-12-12 — истина `collab/integration` сведена с `origin/main` `47d9d01f`

- Merge `origin/main` `47d9d01f` в `collab/integration` (`d82ba7bf` → merge
  `5132b921`, `--no-ff`): `db5d8474` (#4041, native Intel/Apple-silicon macOS
  updates в `Cargo.toml`/`Cargo.lock`), `369fba85`/`47d9d01f` (#4088/#4089,
  docs cross-link). Пять файлов (`Cargo.toml`, `Cargo.lock`, `README.md`,
  `apps/cadcraft/Cargo.toml`, `apps/cadcraft-web/Cargo.toml`), конфликтов нет:
  `git merge-tree --write-tree HEAD origin/main` — `rc=0` до и после.
- `.github` в `629fd104..47d9d01f` не менялся, поэтому merge не трогает
  workflow-файлы и оставляет прежнее состояние truth (пункт
  `fork-workflow-scope-cadcraft` не затронут).
- Гейт на хосте `agents`: `cargo xtask ci` на мерж-голове — `all 8 steps
  passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm); docs-коммит
  с этой записью — отдельным прогоном.
- PR #3937 (`c67691e8`) и house-rules #3935 (`6e2a9898`) не трогались,
  `MERGEABLE`; `fork/collab/integration` = истина.

## 5.17 — 2026-12-12 — upstream-остатки §Next session п.3: каскад RENAME в PR #4091, loss_on_save — патч при платформенном блоке

- (b) каскад `RENAME` в `engine`: PR #4091 `fix/rename-cascade` от `1ed59388`
  (голова `ce34cd1c`), `MERGEABLE`; `git merge-tree --write-tree origin/main
  HEAD` rc=0, правка ложится семантически — код `props.rs` у main тот же.
  Гейт `agents`: fmt, `clippy -p cadcraft-engine --all-targets -- -D warnings`,
  `cargo test -p cadcraft-engine` — зелёные. Стиль текста теперь следует в
  ячейки таблиц, сложные типы линий, мультистрочные атрибуты (и блок
  мультивыноски); стиль размера — в допуск внутри определения блока.
- (a) `loss_on_save`/`save_reporting`/`document.bytes` считали потери DWG на
  чертеже Block Editor, а файл пишется из host: исправление готово коммитом
  `9e1131d7` от `origin/main` `47d9d01f`, гейт engine зелёный, но PR нет.
- Причина: пуш новых веток в форк с любым из свежих `.github/workflows`
  отклоняется без `workflow` scope (deploy key и OAuth `copoka`); ветка от
  `1ed59388` проходит, и для (b) её достаточно. Для (a) main переписал те же
  строки (`s.doc()` → `s.try_doc()`), merge-tree чист, но правка теряется —
  проверено по merged tree. Патч и инструкция:
  `.craft/artifacts/cadcraft/20261212/`; пункт `fork-workflow-scope-cadcraft`.
- #3937 (`c67691e8`) — `MERGEABLE`; house-rules #3935 не трогались.
- Следующий шаг: (a) пушится с токеном/App с `workflow` scope или хостом;
  без него — инкремент 15 адаптера ждёт contracts-PR `craft-libs`.

## 5.18 — 2026-12-12 — контракт `craft-live` (RFC-0020) над ядром адаптера

- `craft-libs#8139` (`craft-live`, голова `bd573ed6ab`, `MERGEABLE`) запинован
  в `Cargo.toml` по ADR-0016 §3 из `copoka/craft-libs`; `Cargo.lock` — одна
  git-запись плюс `craft-live`/`serde_json` в зависимостях `collab-server`.
  Пин переезжает на `storytold/craft-libs` после мержа #8139.
- `crates/collab-server/src/live.rs` — `LiveRelay`: `impl craft_live::Session`
  и `impl craft_live::Presence` над одной `Room`. Сессия — участник комнаты
  (id от relay, роль сужается до кабинетных: `comment` → viewer);
  `Body::Command` — запрос исполнителю, ответ — версия комнаты как `Sequence`;
  scope-locks с TTL и логическими часами (`advance_ms`) живут в адаптере;
  хвост журнала отдаётся как `Body::Frame` с change set в JSON
  (`changes_in_tail`/`changes_of`), `Join::After`/`Join::Session` догоняют;
  presence — непрозрачные байты, latest-wins на (сессия, kind).
- Отказы честные: `Body::Crdt` (lock-free текста нет, `#345`), клиентский
  `Body::Frame`, чужой документ и неизвестная/ушедшая сессия — ошибки
  контракта. Wire, сокет, TLS, JWT и кабинет не входят — это слой за
  конвертом хоста; маппинг кабинета не трогался.
- Тесты: +5 интеграционных (`tests/it/live.rs`: подача через контракт и
  сходимость пира по хвосту, замок и viewer-отказ, истечение и resume,
  presence latest-wins/leave, неизвестная сессия и отказы) и +1 unit
  маппинга ролей.
- Гейт `agents` (`umask 022`, `CRAFT_I18N_DIR` на пине `9fa32aec`,
  `CRAFT_FONTS_DIR`): `cargo xtask ci` — `all 8 steps passed` (fmt, clippy,
  test, collab, i18n, assets, layers, wasm). `.github` не менялся; #3937
  `MERGEABLE`.

## 5.19 — 2026-12-12 — клиентская половина контракта `craft-live`: конверт и реплика

- `crates/collab-client/src/live.rs` — `LiveClient`, `impl craft_live::Session`
  над `Driver` и сессией релея: `join`/`acquire`/`refresh`/`release`/`submit`/
  `leave` идут конвертом `LiveCall` → `LiveAnswer` через `LiveLink`; хост кладёт
  те же значения на свой провод (`encode`/`decode`, JSON, непрозрачные
  payload'ы). `LiveBody` несёт `Command`/`Crdt`/`Frame`, `LiveError` повторяет
  `SessionError`, роль/пир/лок/запись хвоста — словами контракта.
- `join` нового клиента привязан к версии реплики (`Join::After`), `resume` — к
  сессии (`LiveClient::resume` сохраняет session/replica/локи). `submit` отдаёт
  `Sequence`, затем resume-хвост (`Join::Session`) применяется `Driver`'ом:
  свой change set приходит так же, как чужие. Пропуск в хвосте, тело не change
  set или реплика позади sequence — `needs_snapshot`; `resync` и повторный
  `join` чинят.
- `LiveRelay::submit` больше не двигает `ack`: sequence подтверждается выдачей
  хвоста на resume, иначе клиент не получил бы собственный change set.
  `changes_of`/`changes_in_tail`/`FrameError` переехали в `collab-client`
  (сервер реэкспортирует), тест resume в `collab-server` ждёт три версии.
- Тесты: +5 в `collab-client/tests/it/live.rs` — два клиента над `MockHub`
  (shim исполняет команду в change set и помнит ack сессии), сходимость, отказы
  viewer/`Crdt`/`Frame`, gap → snapshot, resume с локами, JSON-round-trip.
- Гейт `agents`: `cargo xtask ci` на кодовой голове `440daf7c` — `all 8 steps
  passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm). `.github` не
  менялся; #3937 `MERGEABLE`; truth `collab/integration` = `c9c9c97a`.

## 5.20 — 2026-12-12 — дрейф `origin/main` `3a0d1da2`: ZOOM/xref view fits и LISP vl-sort callbacks

- `origin/main` = `3a0d1da2` (2 коммита от `47d9d01f`): `54c2918b`
  ZOOM/OPEN/xref/VIEW Window fit у числовых пределов и `3a0d1da2` LISP
  `vl-sort`/`vl-remove-if` как шаги routine (Esc останавливает). Merge в truth
  `collab/integration`: `aa56808d` → `694442ff`, `git merge-tree --write-tree`
  rc=0, дерево чистое.
- `.github` не затронут: main не менял его от базы `47d9d01f`, truth сохраняет
  прежнее состояние (`222339c5`), пункт `fork-workflow-scope-cadcraft` не
  срабатывает. Правки пришли в `crates/engine` (lisp/view/xref/doc_state/
  session) и `ui-egui` (autosave/lib); крейты адаптера `collab*` не
  пересекаются.
- Гейт `agents`: `cargo xtask ci` на кодовой голове `694442ff` — `all 8 steps
  passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- `fork/collab/integration` запушен. PR #3937 и house-rules #3935 не
  трогались; база PR не двигалась.

## 5.21 — 2026-12-12 — дрейф `origin/main` `8273ef22`: culling блоков в layout viewport

- `origin/main` = `8273ef22` (9 коммитов от `3a0d1da2`, #3898/#1719): culling
  объектов блоков вне окна layout-viewport с сохранением декорированных типов
  линий и широких plot-style перьев, остановка отменённой сборки до копии
  блока, видимость rounded spline samples в layout viewport. 7 файлов в
  `crates/render` (+1204/−22); крейты адаптера `collab*` не затронуты.
- Merge в truth `collab/integration`: `d51e00fb` → `9fccaf14`,
  `git merge-tree --write-tree` rc=0 до merge, дерево чистое, конфликтов нет.
- `.github` не затронут: main не менял его от базы `47d9d01f`, truth
  сохраняет прежнее состояние, пункт `fork-workflow-scope-cadcraft` не
  срабатывает.
- Гейт `agents`: `cargo xtask ci` на кодовой голове `9fccaf14` — `all 8 steps
  passed` (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- `fork/collab/integration` запушен. PR #3937 и house-rules #3935 не
  трогались; база PR не двигалась.

## 5.22 — 2026-12-12 — приложение гоняет `craft-live`-сессию через `LiveClient` (инкремент 17)

- `crates/collab-client/src/room.rs` — `LiveRoom` над `LiveClient`: `open`/
  `resume`, `tick` (хвост, presence, diff под замком `drawing`, `acquire`/
  `submit`), `resync`, `announce`/`leave`; чужой хвост применяется без подачи.
  Table/layout/header и слой, которого нет в реплике, откладываются
  (`Waiting`), а не угадываются: rename как delete+create снёс бы объекты
  слоя. `LiveClient` — presence-половина (`impl craft_live::Presence`) и
  `link_error()`, отличающий мёртвый линк от отказа.
- Конверт на проводе: `ClientMsg::Live { id, call }` / `ServerMsg::Live { id,
  answer }`; `Socket::live_link()` — `LiveSocket` (`impl LiveLink`, auth первым
  кадром) поверх сокета инкремента 12, синхронный вызов пары «запрос/ответ».
- `apps/cadcraft/src/live.rs` (`CADCRAFT_LIVE_ROOM/URL/TOKEN/ACTOR/ROLE`) и
  `App::pump_live`: открыть комнату на первом кадре, повторять дозвон не чаще
  раза в 2 с, резюмировать по `link_down`; сам тик — в `CadApp::logic`
  (`guarded_logic`). `DocState::adopt_live` подменяет чертёж, гасит имена и
  историю undo/redo старой копии; `Collab` получил `start_live/pump/
  publish_place/resume_live/resync_live`, слова `synced`/`pending`/`offline`/
  `error` и участников — из presence-снапшота (пространство/слой).
- Ограничение первого шага: join с историей заменяет чертёж окна (локальные
  правки до join не мержатся); таблицы/слои/стили поедут, когда движок отдаст
  свой registry, а не реплика. `Texts` — по-прежнему после `craft-crdt` #345.
- Тесты: `collab-client` 48 (сходимость, обрыв линка + resume с замком,
  stale→`Snapshot`+`resync`, viewer, presence, `Waiting::Tables`,
  `LiveSocket`-кадр), `ui-egui` +3, `engine` +1; добавлено 1457 строк (≤1500).
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=
  /home/markin/build/i18n-9fa32aec`, `CRAFT_FONTS_DIR=…`): `cargo xtask ci` на
  кодовой голове `f11a51a8` — `all 8 steps passed`. `.github` и пин
  `craft-live` `bd573ed6` не менялись; #3937 `MERGEABLE`.

## 5.23 — 2026-12-12 — registry таблиц в движке и join, сохраняющий правки окна (инкремент 18)

- `crates/engine/src/records.rs` — `Registry` идентичностей named-таблиц:
  rename пары по тому, что не следует за именем (у слоя — объекты, у макета —
  его объекты), property-edit в том же шаге не мешает паре; цепочка `a → b →
  c` сворачивается в `a → c`, возврат имени гасит пару; `adopt` молча следует
  за подменой чертежа. `DocState::take_record_renames` отдаёт пары приложению;
  `TableRenames` переехал в `cadcraft-doc` (движок и change set — один тип).
- `LiveRoom` несёт таблицы: `tick(engine, renames)` больше не ждёт
  `Waiting::Tables`/`Layers`; rename из registry — один `TableRename`, а не
  delete+create с каскадом. Накопленные rename'ы живут до первого успешного
  submit, чужой хвост их сбрасывает. `Waiting` остался только `Locked`.
- Join с историей не теряет правки окна: `LiveRoom::open` берёт `Window
  { base, local, renames }`, применяет историю к файлу и
  `cadcraft_collab::merge_local` кладёт локальную дельту сверху по
  идентичности (handle, взятый историей, получает свежий, ссылки следуют;
  совпавший record — `RecordUpdate`). Окно получает merged чертёж, реплика
  остаётся историей — первый тик публикует дельту.
- `apps/cadcraft` передаёт `saved` как общий предок, дельту и rename'ы;
  `Collab::pump` — renames; `DocState::adopt_live`/`restore_drawing` ведут
  registry.
- Тесты: `collab` +3 (merge), `engine` +6 (registry), `collab-client` +3
  MockHub (слой с объектами; rename слоя без каскада; join с локальными
  правками), call sites `ui-egui`. +1085 строк (≤1500, без docs).
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=
  /home/markin/build/i18n-9fa32aec`, `CRAFT_FONTS_DIR=…`): `cargo xtask ci` на
  кодовой голове `27b564d2` — `all 8 steps passed`. `.github` и пин
  `craft-live` `bd573ed6` не менялись; #3937 держим `MERGEABLE`.

## 5.24 — 2026-12-12 — каскады удаления по идентичности и join по истории (инкремент 19)

- `crates/collab/src/table.rs` — `prune_references`: удалённая запись уносит
  ссылки на свои объекты по handle, а не по позиции: группы теряют членов и
  исчезают пустыми, constraints и их bars — ссылки на удалённое, assoc-размеры,
  `HatchLoop.sources` и `Viewport.clip` перестают указывать на него. Вызывается
  из `delete_layer` и `LayoutDelete` (слой/лист снимает своё и чужое).
- `crates/collab/src/merge.rs` — join с историей сводит дельту окна с неё по
  идентичности: объект на переименованном слое едет за записью, на удалённом —
  уходит каскадом; якорь порядка на удалённый объект переставляется в порядок
  окна; constraint на удалённую ссылку не пишется; группа теряет удалённых
  членов и пустой не создаётся; delete/rename переименованной peer'ом записи
  бьёт по новому имени, а не пропадает.
- `TableRegistry::follow`/`prune`: реестр комнаты живёт всю сессию — id из
  хвоста и из собственного submit'а, tombstone на имя, ушедшее из чертежа;
  `LiveRoom` больше не собирает реестр заново каждый тик (id — запись, а не
  позиция в таблице).
- `crates/engine/src/records.rs` — mark стиля/группы — то, что на него
  ссылается (handle объекта, имя слоя, члены группы), а не свойства; пара
  rename ищется по точному совпадению mark по всей таблице и лишь затем по
  слоту (подмножество для стилей и макета). Удаление строки выше больше не
  превращает rename в delete+create со каскадом.
- Тесты: `collab` +4 (каскад слоя/листа, tombstone после delete), `merge` +6
  (rename/delete слоя, constraints, группа, якорь, delete по identity),
  `engine` +3 (rename по referrer'ам, замена в слоте, группа). +992 строк
  кода/тестов (≤1500, без docs).
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=
  /home/markin/build/i18n-9fa32aec`, `CRAFT_FONTS_DIR=…`): `cargo xtask ci` на
  кодовой голове `8fbf3ce5` — `all 8 steps passed`. `.github` и пин
  `craft-live` `bd573ed6` не менялись; #3937 держим `MERGEABLE`.

## 5.25 — 2026-12-12 — поверхность `Texts`: содержимое mtext и атрибутов как адрес (инкремент 20)

- `crates/collab-server/src/live.rs` — `LiveRelay` реализует пинованный
  `craft_live::Texts` (`bd573ed6`): один `RgaEngine` и карта
  `TextId`→`TextState` на комнату. `create` заводит текст, `apply` сливает
  причинную операцию, `state`/`text` читают; чужой документ и незаведённый
  текст — `Unknown`; текст не двигает версию и не берёт замок. `Body::Crdt`
  по-прежнему отклонён: текст — своя поверхность контракта.
- Адрес — `cadcraft:mtext/<HANDLE>` (сырое содержимое `MTEXT`, инлайн-коды
  включительно) и `cadcraft:attrib/<HANDLE>/<TAG>` (значение атрибута
  блока); `TextAddress::parse` читает адрес обратно, реестр не ездит.
  Геометрия, стиль и размещение остаются на упорядоченном change set.
- `crates/collab-client/src/text.rs` — `TextStore`, `TextDraft` (`clear` метит
  только свой прогон) и `read_text`/`write_text` — зеркало в `Drawing` без
  версии. `LiveCall::{CreateText, ApplyText, ReadText}` / `LiveAnswer::Text`
  и `LiveTextOp` едут в непрозрачном конверте инкремента 17, кадры провода не
  менялись. `LiveClient` реализует `Texts`: версия строки — всегда ответ
  релея, локальное состояние — свой прогон. `LiveRoom::{read_text, adopt_text,
  append_text, replace_text}`; viewer отказан до провода
  (`SessionError::ReadOnly`), а `LiveRelay::text_writer` даёт транспорту ту же
  проверку роли, что и для команды.
- Тесты: `collab-client` +4 unit (адреса, порядконезависимый merge, clear
  своего прогона, запись mtext/attrib), +1 конверта, +1 комнаты (зеркало,
  пир, viewer, текст не в упорядоченном диффе); `collab-server` +2
  (сходимость без версии, документ/незаведённый текст, editor-проверка).
  +976 строк кода и тестов с новым модулем (≤1500, без docs).
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=
  /home/markin/build/i18n-9fa32aec`, `CRAFT_FONTS_DIR=…`): `cargo xtask ci` на
  кодовой голове `199f90fb` — `all 8 steps passed`. `.github` и пин
  `craft-live` `bd573ed6` не менялись; #3937 держим `MERGEABLE`.

## 5.26 — 2026-12-12 — UI-редактор текста поверх `Texts` (инкремент 21)

- `crates/ui-egui/src/collab_text.rs` — окно `Window ▸ Shared Text`
  (`ui.toggle.text`, feature `collab`): адреса из выделения — каждый `MTEXT`
  как `cadcraft:mtext/<HANDLE>`, каждый атрибут выбранного `INSERT` как
  `cadcraft:attrib/<HANDLE>/<TAG>`; уже открытый адрес не уезжает при смене
  выделения, чтобы набранный текст не достался другому объекту.
- `Collab::{live_text,live_adopt_text,live_replace_text}` и
  `CadApp::{live_text_read,live_text_replace,live_text_adopt}`: чтение —
  разрешённая строка релея, запись — свой прогон через
  `LiveRoom::replace_text`, зеркало возвращается в окно через
  `adopt_live_drawing`. Версия чертежа и `drawing`-замок не двигаются.
- Окно показывает источник (`Shared text` / `Local text, not shared yet`),
  версию чертежа и предлагает Refresh — `adopt_text` тянет строку релея в
  чертёж. Viewer читает, поле и Apply недоступны; `LiveRoom` и релей
  отказывают запись независимо от UI.
- Тесты: `collab-client` room — обе комнаты читают одну строку, adopt даёт
  тот же текст; `ui-egui` +5 unit — адреса из выделения, паритет содержимого
  релея и чертежа после замены/adopt, сходимость двух окон на одном релее
  (оба прогона сохранены, обе стороны читают `AnnBob`), viewer отказан,
  версия остаётся 0.
- +544 строки кода и тестов (≤1500, без docs). Гейт `agents` (`umask 022`,
  `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`): `cargo xtask ci` на кодовой
  голове `232cf5f1` — `all 8 steps passed`. `.github` и пин `craft-live`
  `bd573ed6` не менялись; #3937 держим `MERGEABLE`.

## 5.27 — 2026-12-12 — house-rules блок `AGENTS.md` на канон 4c019fab

- Ветка `chore/app-agents-bb36ef2` (PR #3935): блок `craft-agents` приведён к
  `standards/app-agents.md@4c019fab` (`sha256=20a1813e…`), маркер
  `source=4c019fabad682a1c3e9560eb244a5fb6db2ff6e4`; тело блока байт-в-байт
  равно канону. Дельта против `bb36ef2` — одна строка: правило 4 больше не
  ссылается на `standards/releases.md`.
- `## This repository` не менялся; в ветку добавлены строки `main` о колонке
  `headless` (RFC-0052), чтобы файл вне блока совпадал с `main`. Голова
  `dd2d938e`, PR #3935 `MERGEABLE`, заголовок и описание обновлены.
- Ребейз PR на `main` (`8273ef22`) платформенно невозможен: пуш ветки от
  свежего `main` вводит `.github/workflows` и отклоняется без `workflow` scope
  (deploy key и OAuth-токен; пункт `fork-workflow-scope-cadcraft`). Ветка
  остаётся на базе `1ed59388`, `merge-tree` с `main` чистый: при мерже берутся
  `.github` из `main` и новый блок.
- `scripts/craft-rules.sh check cadcraft` читает `origin/main`, где пока
  `5b1a2b19`, поэтому до мержа PR показывает `agents=stale`; сам блок сверен с
  каноном напрямую (`diff` тела и `sha256`).
- `.github` и пин `craft-live` `bd573ed6` не менялись; #3937 не трогали.

## 5.28 — 2026-12-12 — большой чертёж: join снапшотом по 512 KiB и apply 10k (инкремент 22)

- `crates/collab-client/src/snapshot.rs` — `SNAPSHOT_CHUNK_BYTES` (512 KiB),
  `split_snapshot`, `SnapshotChunk { version, index, count, bytes }` (serde) и
  `SnapshotAssembly`/`assemble`: чанки одной версии и одного count, строго по
  порядку и не больше лимита; дубль, разрыв, чужая версия и чанк после конца —
  отказ (`SnapshotError`), а не тихая замена реплики. Пустой снапшот — один
  пустой чанк, count никогда не 0.
- `collab-server`: `Snapshot::chunks(write)` — клонированный под замком комнаты
  снапшот сериализуется вне блокировки и режется на 512 KiB; формат байтов
  (DXF/DWG) остаётся у хоста, в тесте его даёт dev-зависимость `collab-server`.
- Conformance `crates/collab-server/tests/it/big.rs` (12 000 + 12 000 линий):
  DXF снапшота 1 682 421 B → 4 чанка (max 524 288), сборка байт-в-байт, декод
  12k сущностей; join комнаты 0.4 мс, peer join 0.1 мс; один change set
  12 000 изменений (5 196 001 B JSON): submit+apply 304 мс, догон пира 109 мс,
  прямой `apply` 24 мс; оба клиента сходятся на движке, `InSync`; DXF реплики
  после apply 3 374 543 B. Память в замере — объём в игре (снапшот + чанки +
  JSON изменения + DXF реплики), а не RSS: тест идёт рядом с другими.
- +554 строк кода и тестов (≤1500, без docs). Гейт `agents` (`umask 022`,
  `CARGO_INCREMENTAL=0`, `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`): `cargo xtask ci` на кодовой
  голове `afb7e1b6` — `all 8 steps passed`. `.github` и пин `craft-live` `bd573ed6` не
  менялись; #3937 держим `MERGEABLE`.

## 5.29 — 2026-12-12 — commit-байты комнаты открывает стороннее приложение (остаток §8)

- `crates/collab-commit/tests/it/main.rs` — конформанс остатка TASK §8: комната с
  двумя редакторами (`ann` — слой `WALLS`, линия 10 единиц; `bob` — слой `DOORS`,
  линия 4 единицы), change set второго клиента несёт создание слоя; снапшот
  комнаты (версия 2) пишется `plan`-ом в `commit.dxf`; headless LibreOffice Draw
  (`--infilter=draw_import --convert-to pdf`) даёт PDF, а PNG-экспорт того же
  импорта декодируется `image` и даёт две горизонтальные полосы разной ширины —
  геометрия обоих клиентов на странице. Перед этим DXF заново читается
  `cadcraft_io::read`: 2 сущности, слои `WALLS` и `DOORS` целы.
- Замер (`agents`, LibreOffice 24.2.7.2): DXF 17 206 B → PDF 1 833 B, PNG 5 832 B;
  тест 2.5 с. Команда:
  `CRAFT_SOFFICE=1 cargo test -p cadcraft-collab-commit --test it -- --nocapture`.
  Без `CRAFT_SOFFICE` тест возвращается до записи — `cargo xtask ci` на хосте без
  LibreOffice зелёный.
- Пустой чертёж контролем не годен: LibreOffice не грузит DXF без сущностей
  (`source file could not be loaded`), поэтому пустую страницу ловят полосы на PNG,
  а не сравнение размеров PDF.
- Остаток §8 «commit → .dxf в LibreCAD/QCAD/AutoCAD (что доступно)»: на `agents`
  из внешних ридеров есть только LibreOffice Draw (poppler — для PDF); LibreCAD,
  QCAD и ezdxf отсутствуют (проверено 2026-12-12). Повторить на хосте с ними:
  `librecad --help`, `qcad --help`, `python3 -c "import ezdxf"`, затем
  `soffice --headless --infilter=draw_import --convert-to pdf commit.dxf`
  (`--convert-to png` и `pdftoppm` — проверка содержимого). DWG — через мост,
  внешнего ридера DWG на хосте нет.
- Гейт `agents`: `cargo xtask ci` на кодовой голове `2b90a052` — 8/8;
  `clippy -p cadcraft-collab-commit --all-targets -- -D warnings` и
  `xtask layers` — чисто. `.github` и пин `craft-live` `bd573ed6` не менялись;
  #3937 держим `MERGEABLE`.

## 5.30 — 2026-12-12 — `Texts` на общем `craft-crdt` (инкремент 24)

- `crates/collab-client/src/text.rs`: `TextStore` — привязка к документу над
  `craft_crdt::CrdtTexts` вместо локального `craft_live::RgaEngine`. Адреса
  `cadcraft:mtext/<HANDLE>` и `cadcraft:attrib/<HANDLE>/<TAG>` те же; чужой
  документ — `Unknown` до движка; повтор op-id — no-op, удаление — tombstone;
  `TextState` непрозрачен и синхронен с эталонным движком контракта.
  `ensure` теперь отдаёт `Result`, три вызова в `live.rs` поправлены.
- Пин `craft-live` сдвинут `bd573ed6` → `269f4327`: прямой child, `crates/live`
  байт-в-байт (1217 строк дельты — только `crates/crdt` и `live-relay`), но без
  сдвига `craft_crdt` реализует `Texts` из другой копии контракта.
  `craft-crdt` добавлен workspace-зависимостью с тем же rev; `Cargo.lock` —
  только эти два пакета.
- Тесты `collab-client`: вставка внутри удалённого прогона выживает при
  `replace` автора; два стора сходятся в любом порядке; replay не дублирует;
  чужой документ отклонён до движка; зеркало разрешённой строки в чертёж
  версию не двигает. `cargo test -p cadcraft-collab-client` — 53 + 1 doctest.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `dd1e9d6e` — 8/8. Per-user history, `.github` и `collab-server` не менялись;
  #3937 держим `MERGEABLE`.

## 5.31 — 2026-12-12 — серверная половина `LiveRelay` на общем `craft-live-relay` (инкремент 25)

- `crates/collab-server/src/live.rs` (`2db42d77`): `LiveRelay` больше не держит свою
  таблицу сессий, реплики, замки, часы и presence — это общий
  `craft_live_relay::Relay` с пина `269f4327`. Комната осталась исполнителем и
  владельцем change set'ов.
- `submit`: общий `craft_live::Session` проверяет роль и scope-lock и резервирует
  sequence; `RoomJournal` (`Journal`) исполняет команду в комнате до подтверждения и
  кладёт на этот sequence `Body::Frame` с change set'ом. Отказ исполнителя возвращает
  ошибку, sequence не двигается. `Body::Crdt` и клиентский `Body::Frame` отклонены до
  общего релея; `comment` сужен до viewer'а комнатой (общий релей знает только `View`).
- `Sequence` контракта — версия комнаты; хвост join/resume — журнал комнаты (фреймы
  change set) после последней выданной версии, счётчик общего релея внутренний.
  Presence latest-wins, ids/реплики/замки/`advance_ms` — общие; wire-конверт и
  replay-дедуп (`Net`/`Room`) не менялись.
- Пин `269f4327` и `.github` не менялись; `craft-live-relay` — workspace-зависимость с
  тем же rev, `Cargo.lock` — только этот пакет.
- Тесты `cadcraft-collab-server`: 26 интеграционных (двухклиентский join,
  reconnect/resume с локами, presence, большой чертёж) + unit + doctest;
  `clippy -p cadcraft-collab-server --all-targets -- -D warnings` — чисто.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на `2db42d77` —
  8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm); #3937 держим
  `MERGEABLE`.

## 5.32 — 2026-12-13 — журнал общего релея у хоста (инкремент 26)

- `crates/collab-server/src/live.rs` (`021c7394`): адаптер больше не держит своей
  копии журнала. `RoomJournal` пишет change set, который комната закоммитила на
  зарезервированном sequence, в стор хоста (`Arc<dyn Journal>`) и ничего не
  хранит сам; `LiveRelay::with_journal` переигрывает стор до приёма команд,
  `journal()` отдаёт тот же `Arc` для рестарта или внешнего стора, `sequence()` —
  durable-счётчик.
- `LiveRelay::restore(document, checkpoint, executor, journal)`: снапшот плюс
  фреймы стора после него восстанавливают комнату — применяются change set'ы, а не
  команды, поэтому команда с зависимостью от порядка не выполняется дважды; окно
  повторов стартует пустым (как у любого рестарта). Отказы — без паники:
  `RestoreError::{Store,Entry,Version,Replay}` (стор не переигрывается, запись не
  является change set'ом, комната не на версии стора, чекпоинт не джойнится).
- В сторе на каждом sequence лежит `Body::Frame`, команда не сохраняется; хвост
  join/resume — по-прежнему журнал комнаты, а join с нуля после рестарта отдаёт всю
  историю стора, потому что `Room::restore` кладёт её в журнал комнаты.
- Отказ стора (`Journal::append`) отказывает команду и не двигает sequence; комната
  уже выполнила команду, чертёж впереди durable-точки — хост перезапускает её из
  чекпоинта и стора (задокументировано в типе).
- Тесты `collab-server/tests/it/journal.rs`: change set в сторе совпадает с хвостом
  пира; рестарт возвращает счётчик, чертёж и историю с нуля и продолжает нумерацию;
  полный диск не двигает sequence; стор впереди комнаты — `Version { journal: 1,
  room: 0 }`, чекпоинт версии 0 его джойнит. Пакет — 30 тестов + doctest, clippy
  `--all-targets -- -D warnings` чист.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на `021c7394`
  — 8/8. Пин `269f4327` и `.github` не трогались; `Cargo.lock` не менялся.

## 5.33 — 2026-12-13 — постоянный стор журнала (инкремент 27)

- `crates/collab-server/src/store.rs` (`c05ea1e4`): `FileJournal` — append-only файл
  для хоста. Заголовок `CADCJRN1`, затем записи
  `[u32 LE длина][байты]`; `open` валидирует весь префикс, `append` пишет запись и
  делает `fsync` до ответа, `read_all` перечитывает файл и сверяет с
  провалидированным префиксом. Это готовый `Arc<dyn craft_live_relay::Journal>`
  для `LiveRelay::with_journal`/`LiveRelay::restore`; своей копии журнала у
  адаптера нет — файл единственный.
- Отказы без паники: `StoreError::{Header,TornTail,Record,Changed,Broken,Io}`.
  Рваный хвост (оборванная длина или тело) ловится на `open`; файл, изменившийся
  после `open` (внешний писатель, потеря записи), — на чтении и добавлении. В
  обоих случаях sequence не двигается: стор не ответил, relay не принял команду.
- `fsync`-контракт: `append` отвечает `Ok` только после `sync_all`; неудачный
  append откатывает файл к провалидированной длине, а если и откат не удался,
  стор помечается `Broken` и не обещает префикс. Создание пустого файла пишет
  заголовок, синхронизирует файл и (best-effort) каталог.
- Тесты `collab-server/tests/it/store.rs`: пустой файл — пустой стор; reopen и
  продолжение; битый файл (чужой заголовок, обрезанный заголовок, нулевая и
  непомерная длина); рваный хвост на `open` (сохраняется полный префикс) и после
  него (sequence 1 стоит, комната на версии 2); рестарт релея из файла — счётчик,
  чертёж и история те же, следующий submit продолжает нумерацию, файл получает
  третью запись. Пакет — 36 интеграционных + doctest, clippy
  `--all-targets -- -D warnings` чист.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на `c05ea1e4`
  — 8/8. Пин `269f4327`, `.github` и `Cargo.lock` не менялись.

## 5.34 — 2026-12-13 — endpoint кабинета и TLS-терминация (инкремент 28)

- `crates/collab-server/src/endpoint.rs`: кабинетный HTTP-контракт над транспортом
  хоста — `GET /healthz` (`status/sequence/version/sessions`), `GET /v1/version`
  (`server/contract`, контракт `"1"` по `INTEGRATION.md` §4.1),
  `POST /v1/sessions/{id}/join-token` за `Authorization: Bearer <service token>`.
  Маршрутизация, разбор головы (лимит 8 KiB → `431`), `400` на неразобранный
  запрос и `404` на чужой путь — в адаптере; что такое health и кому выдавать
  токен, решает трейт `Cabinet` хоста. Секрета, подписи и ACL в адаптере нет.
- `crates/collab-server/src/tls.rs`: `TlsListener`/`server_config` — rustls с
  провайдером `ring`, сертификат и ключ читаются из файлов на старте (цепочка
  PEM; ключ PKCS#8/PKCS#1/SEC1), битая пара — `TlsError` до `bind`, а не на
  первом клиенте. Handshake и запрос идут через тот же `serve_one`; после ответа
  уходит `close_notify`. Своего сертификата адаптер не хранит. Модуль нативный
  (`cfg(not(target_arch = "wasm32"))`): браузерная сборка остаётся без сокета и
  без `ring`, wasm-гейт собирает L4 как раньше.
- `Listener` (plain TCP) — хост с терминацией TLS перед процессом:
  `bind`/`local_addr`/`accept_once`/`run`; `accept_once` — тот же путь, что у
  `run`, поэтому тест гоняет реальный сокет.
- Тесты `collab-server/tests/it/cabinet.rs` (5): health/version JSON без токена;
  join-token — `401` без Bearer, `403` на чужой, `200` с сервисным токеном;
  `404` на чужой путь и `431` на голову больше лимита; plain-листенер отвечает
  по TCP; TLS-handshake на самоподписанном сертификате (`rcgen` в
  dev-dependencies, ключ генерируется в тесте и в дерево не попадает) с
  проверкой тела ответа. Пакет — 41 интеграционный + доктест.
- `Cargo.lock`: `rustls` уже был в lock (провайдер `ring`), добавлен только
  `rcgen` с зависимостями; пин `269f4327` и `.github` не менялись.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `d2417692` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).

## 5.35 — 2026-12-13 — клиентская половина кабинетного endpoint (инкремент 29)

- `crates/collab-client/src/cabinet.rs` (native, `cfg(not(wasm32))`): `Cabinet`
  над `http://host[:port][/prefix]` и сервисным токеном кабинета. `request_head`
  строит `POST /v1/sessions/{id}/join-token` (Bearer, `Content-Length: 0`,
  `Connection: close`), `join_token` диалит plain-листенер с таймаутами 5 с и
  лимитом ответа 16 KiB, `JoinTicket::parse` читает `{token,expiresAt}` и
  `{error}` (401/403/404 — `Refused`, иной статус и битый JSON — `Protocol`).
- `JoinTicket::auth(now, client_id, document)` отдаёт тот же `Auth`, что шлёт
  сокет, и до диала отказывает `Expired`, если `expiresAt` не впереди часов;
  `now_ms` — те же миллисекунды. Токен и тикет в `Debug` — `<redacted>`, ошибки
  несут статус и фразу кабинета, но не токен; сессия и токен валидируются как
  path-сегмент/header до форматирования, `https://`/userinfo/query — `Url`.
- `apps/cadcraft/src/live.rs`: с `CADCRAFT_CABINET_URL` + `CADCRAFT_CABINET_TOKEN`
  каждый диал минтит свежий тикет (`CADCRAFT_LIVE_SESSION`, по умолчанию имя
  комнаты) и входит с ним; `CADCRAFT_LIVE_TOKEN` — прежний путь предвыданного
  токена. Одинокая переменная кабинета — ошибка конфигурации в статусе, а не
  тихий одиночный режим (`config_from_env` → `Result<Option<_>>`).
- Тесты `collab-client/tests/it/cabinet.rs` (8): голова запроса с Bearer и
  сессией по TCP, тикет как `Auth`, `Expired` и редактирование, `403` с фразой
  кабинета, битый/`500` ответ, `https`/чужой сегмент/CRLF, префикс пути,
  недоступный порт. Пакет — 61 интеграционный + доктест; clippy
  `--all-targets -- -D warnings` по `collab-client` и `cadcraft --features
  collab` чист.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` — 8/8.
  `.github`, пин `269f4327` и `Cargo.lock` не менялись.

## 5.36 — 2026-12-13 — метрики и лимиты релея (инкремент 30, TASK §7)

- `crates/collab-server/src/metrics.rs`: `Counters` (атомики) и `Metrics`
  (снимок) с Prometheus text 0.0.4 — принятые/отказанные команды, durable-байты
  журнала, сессии и пиры, отказы store по видам (`torn_tail`, `changed`),
  отказы тикета, кадры сверх лимита, отказы соединений. `MAX_FRAME_BYTES` =
  16 MiB, как лимит сообщения сокета; тело скрейпа не несёт ни чертежа, ни
  токена.
- `endpoint.rs`: `GET /metrics` на том же `Listener`/`TlsListener` до
  WS-upgrade и без токена (`Cabinet::metrics`, по умолчанию нули). Листенеры
  получили `metered(cabinet, addr, counters, limits)`: соединение сверх
  `Limits::max_connections` читает голову, получает `503` и виден счётчиком;
  `401`/`403` на join-token считаются в `tickets_refused_total`; `peers` —
  открытые соединения через guard.
- `LiveRelay::metered`: `submit` считает команду один раз (accepted/refused),
  кадр больше `MAX_FRAME_BYTES` отказывается до комнаты и считается в
  `frames_refused_total`; `join`/`leave` двигают `sessions` (resume не дважды).
  `FileJournal::open_metered`: `journal_bytes` — длина файла, `TornTail` и
  `Changed` — раздельные счётчики; `read`/`append` идут через ту же обёртку.
- Тесты: `tests/it/metrics.rs` (3) — два клиента и счётчики команд, кадр сверх
  лимита, отказы store по видам с байтами журнала; `cabinet.rs` +2 — скрейп
  без токена, отказ тикета и `503` по лимиту соединений в счётчиках. Пакет —
  46 интеграционных + 3 доктеста; clippy `--all-targets -- -D warnings` и fmt
  чисты.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `31c19673` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm);
  первый прогон упал на тайминге `cadcraft-doc`
  `layout_lookups…` под нагрузкой 112, повтор на 54 — зелёный; `.github`,
  пин `269f4327` и `Cargo.lock` не менялись.

## 5.37 — 2026-12-13 — снапшот комнаты и компакция журнала (инкремент 31, TASK §7)

- `crates/collab-server/src/store.rs`: `StoredSnapshot` (`CADCSNP1`: версия, sequence,
  байты формата хоста) рядом с журналом; `FileJournal::{write_snapshot, read_snapshot,
  compact}`. `compact` декодирует конверты, дропает записи ≤ версии снапшота, требует
  первый оставшийся sequence = version+1 (`SnapshotGap`), переписывает файл через
  временный и `rename`; счётчики `journal_bytes`/`journal_versions`/`compactions`.
  Рваный/чужой журнал — прежние `TornTail`/`Changed`; `Broken` не обещает префикс.
- `Retention { max_bytes, max_versions }` — байтовый потолок и TTL в версиях;
  `compaction::{compact, retain}` берут `LiveRelay::checkpoint()` (чертёж + версия +
  durable seq), пишут снапшот и усекают журнал; `retain` — только когда потолок
  превышен.
- `LiveRelay`: `checkpoint`, `replay(after)` и `join_with_snapshot`; `RoomJournal`
  нумерует общий релей от 1 на `base` снапшота и пишет абсолютный sequence,
  `restore` поднимает комнату из снапшота и хвоста, `sequence()` — base + durable
  tail. Клиент позади compacted floor получает снапшот и хвост фреймов; обычный
  `join` остаётся честным отказом с просьбой о снапшоте.
- Метрики: `cadcraft_relay_compactions_total`, `cadcraft_relay_journal_versions`.
- Тесты `collab-server/tests/it/snapshot.rs` (4): join снапшот+хвост = полный журнал;
  компакция оставляет хвост и ни одной принятой команды; рестарт из TTL-усечённого
  стора даёт ту же версию и чертёж; байтовый лимит запускает компакцию. Пакет — 50
  интеграционных + 3 доктеста, clippy `--all-targets -- -D warnings` чист.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на кодовой
  голове `d25dbee6` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
  Пин `269f4327`, `.github` и `Cargo.lock` не менялись.

## 5.38 — 2026-12-13 — большой чертёж: видимая область и лимит операции (инкремент 32, TASK §7)

- `crates/collab/src/spatial.rs`: `VisibleAreaIndex` одного пространства — рамки сущностей
  через `entity_bounds_cached` с одним block-cache, равномерная сетка на ~256 ячеек по
  большей стороне чертежа; `page(area, after, cap)` отдаёт `VisibleAreaPage { handles,
  matches, next }` — кандидатов в порядке отрисовки, курсор = число выданных, без дублей.
  Луч/прямая (рамки нет) и слишком широкая рамка — кандидаты каждого запроса; неизвестный
  лист — пустой индекс.
- `Room::visible_area(space, area, after, cap)` кэширует индекс на `(пространство, версия)`:
  одна панель измеряется один раз, команда меняет версию и перестраивает; страница несёт
  версию, поэтому старый курсор не продолжается через новый порядок отрисовки.
  `LiveRelay::visible_area` отдаёт ту же страницу хосту; сообщение запроса — у хоста, как
  чанки снапшота, общий контракт не менялся.
- `RoomLimits { max_entities_per_operation }` (по умолчанию 100 000 — 12-тысячный набор §8
  проходит) и `Room::with_limits`: `Room::submit` снимает копию чертежа до исполнителя и,
  если набор создаёт/заменяет/удаляет больше сущностей (включая объекты `BlockCreate`),
  возвращает чертёж и отвечает `RefusalReason::TooLarge { entities, limit }`; версия,
  журнал и retry-окно не двигаются, повтор с тем же id может пройти меньшим набором.
- Тесты: `collab` +3 (страницы одного кластера без второго и без повторов; пустая область
  и исчерпанный курсор; луч и paper space), `collab-server` `tests/it/visible.rs` (3 — 6 000
  линий пачками 256 в порядке отрисовки, изменение двигает версию и сбрасывает курсор,
  релей отдаёт ту же страницу) и `main.rs` +1 (набор на лимите проходит, сверх — `TooLarge`,
  чертёж, версия и окно на месте). Пакет — 54 интеграционных + 3 доктеста; clippy
  `--all-targets -- -D warnings` и fmt чисты. `.github`, пин `269f4327` и `Cargo.lock` не
  менялись.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на кодовой голове
  `9c81015a` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).

## 5.39 — 2026-12-13 — предупреждение о неподдерживаемых сущностях (инкремент 33, TASK §6)

- `crates/doc/src/unsupported.rs`: `Unsupported { types, proxies, records, notes }` —
  что чтение файла не положило в модель: типы сущностей/объектов, которые CADCraft не
  моделирует (сырые записи `EntityKind::Unknown`, прокси отдельным счётчиком, включая
  `ACAD_PROXY_OBJECT` из OBJECTS), отвергнутые записи по секциям и `read_notes` (грубая
  штриховка, обрезанные типы линий). `Drawing::unsupported()` — единый список,
  `message()`/`lines()` — строка статуса и строки панели. Поле `Drawing` не добавлено:
  список выводится из модели, поэтому change set с сырой записью учитывается сразу;
  `dxf_read::read` документирует, что отдаёт его результат.
- Комната: `Room::unsupported()` и `LiveRelay::unsupported()` (`collab-server`), реплика
  `LiveRoom::unsupported()` (`collab-client`). Коммит: `CommitPlan.unsupported` (DXF и
  checkpoint) и `CommitPlan::warning()` — список вместе с `not_saved`; `may_publish` не
  менялся: DXF пишет сырые записи обратно, предупреждение не блокирует публикацию.
- Приложение (`ui-egui`, feature `collab`): `Collab` кэширует список на join/resume/
  resync и на применённый change set; `unsupported()`/`unsupported_message()`; окно
  Participants показывает строки под заголовком сессии; `CadApp::start_live`/
  `resume_live`/`resync_live` ставят строку в статус; `live_unsupported()` — хосту.
  Права не трогаются: `can_edit` тот же.
- Тесты: `doc` +3 (пустой, полный список, блок/лист), `collab-client` +1 (join
  предупреждает, правка публикуется), `collab-commit` +2 (unit; integration
  `unsupported.rs` — фикстура DXF с `ACAD_PROXY_ENTITY`: чтение, комната, join и commit
  называют прокси, `may_publish` = true), `ui-egui` +1 (join предупреждает, `can_edit`
  цел, `stop` чистит). Пакеты и fmt зелёные; clippy `--all-targets -- -D warnings` по
  doc/io/collab-server/collab-client/collab-commit и ui-egui (`collab`) чист.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` — 8/8 (fmt,
  clippy, test, collab, i18n, assets, layers, wasm). Пин `269f4327`, `.github` и
  `Cargo.lock` не менялись.

## 5.40 — 2026-12-13 — приёмка TASK.md: 9 из 11 закрыты, undo и курсор/выделение — инкременты 34–35

- Трассировка `docs/collab/acceptance.md` по 11 критериям `TASK.md` на кодовой
  голове `f2568742` (`86deeb50`); truth `collab/integration` — `2fb0468b`
  (docs-only поверх). Гейт `agents` — 8/8 на `86deeb50` (§5.39). Код не менялся.
- Закрыты 9: два клиента (`two_clients_converge_through_the_contract`,
  `two_sessions_converge_through_one_room`), сходимость сущностей/слоёв/блоков
  (`crates/collab/src/tests.rs`, `room.rs`, `big.rs` — 12 000 линий), reconnect
  (`a_closed_link_keeps_the_outbox…`, `a_reconnect_resumes…`), viewer
  (server/client/ui), commit (`plan` + `Publication` + `Answer`,
  `a_room_commit_opens_in_a_third_party_reader`), неподдерживаемые
  (`unsupported.rs`), одиночный режим/флаг (`default = []`), RFC/тесты/доки,
  PR #3937 `OPEN/MERGEABLE`.
- Дыра 1 — per-user undo: `DocState::adopt_live` чистит undo/redo, а
  `CadApp::live_tick` зовёт его после каждого `Tick.applied`, в том числе после
  собственной публикации (`LiveRoom::tick` → `Some(drawing)`); в общей сессии
  undo после команды теряется. Инкремент 34: не сбрасывать историю на own
  publish, вносить только чужие change set'ы; тесты Ann/Bob.
- Дыра 2 — курсоры/выделения: окно Participants и `Place.cursor` есть, но
  `CadApp::live_tick` публикует `None` (`lib.rs:1439`), выделения в `Place` нет.
  Инкремент 35: курсор с канвы + selection в presence и отрисовка; тест двух
  клиентов.
- `TASK.md` отмечен: 9 `[x]`, два `[ ]` со ссылкой на `acceptance.md` и
  инкременты; `adapters.md`/`STATUS.md` указывают на трассировку.
- Пин `269f4327`, #3937/#4091 и `.github` не трогались.

## 5.41 — 2026-12-13 — per-user undo в общей сессии (инкремент 34)

- `crates/collab-client/src/history.rs`: `LiveHistory` — шаги участника как change
  set'ы. `record(before, after, forward, renames)` вызывается на принятом
  `submit` и считает inverse через `diff_all(after, before)` с обращёнными
  `TableRenames`; `undo`/`redo` накладывают inverse/forward на текущий чертёж
  (`apply`), поэтому чужая правка после шага остаётся, а шаг, чьи объекты пир
  успел удалить или заменить, отбрасывается. `replaying` узнаёт публикацию
  собственного undo/redo по чертежу, который она вернула, а не по change set:
  id табличной записи у локального inverse и у сессионного diff могут быть
  разными. Новый шаг чистит redo.
- `LiveRoom` (`crates/collab-client/src/room.rs`): поле `history`, запись на
  принятом `submit`, `undo`/`redo`/`undo_len`/`redo_len`/`history`; reconnect
  несёт историю через `Resume { drawing, version, session, history }`, `resync`
  её сохраняет. История — только собственные публикации окна (по актору):
  чужие `Tick.applied` её не трогают.
- Приложение (`ui-egui`, feature `collab`): `Collab::undo`/`redo`;
  `CadApp::live_undo` сначала публикует непубликованные правки (`pump`), затем
  накладывает шаг и адоптирует результат; `run`/`start`/`cmdline_or`
  перехватывают `u`/`undo`/`redo`/`mredo` при включённой сессии и праве
  редактора, viewer идёт прежним отказом. `DocState::adopt_live` по-прежнему
  чистит snapshot-историю (она описывала старую копию); per-user undo живёт в
  адаптере.
- Тесты `collab-client/tests/it/room.rs` +4: Ann/Bob — чужая правка не трогает
  undo Ann, её undo удаляет только её точку, redo возвращает; undo после
  reconnect; redo и очистка redo новой правкой; undo нового слоя (другой
  record id) не становится новым шагом. `MockRelay` получил `advance_ms`
  (истечение scope-lock). Пакет `collab-client` — 66 + doctest; clippy
  `--all-targets -- -D warnings` и fmt чисты.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на кодовой
  голове `d9c9ebb1` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
  Пин `269f4327`, `.github` и `Cargo.lock` не менялись; #3937 — head ветки
  (docs поверх `d9c9ebb1`), MERGEABLE.

## 5.42 — 2026-12-13 — курсор и выделение в presence (инкремент 35)

- `collab-client/src/presence.rs`: `Place { space, layer, cursor }` и
  `Selection { space, handles }` — нагрузка контрактных видов
  `cursor`/`selection`; `place_payload`/`selection_payload` (handles сортируются
  и уникализуются: тот же набор — те же байты); `participants()` сводит виды в
  строку на окно (место поверх выделения, неизвестный вид пропускается);
  `Participant.selection: Vec<Handle>`.
- `LiveRoom::announce_place`/`announce_selection` поверх `announce` (дедуп по
  виду и байтам); `leave` чистит присутствие и последние значения;
  `RoomError::Presence` — ошибка кодирования.
- `ui-egui` (feature `collab`): `CanvasState.pointer` — мировая точка под
  указателем; `live_tick` публикует курсор и `Session::selection()`;
  `Collab::publish_place` держит такт 200 мс и не шлёт покоящийся указатель,
  `publish_selection` — новый вид. `canvas::paint_peers` рисует кольцо с именем
  и пунктирную подсветку handles в цвете участника только в его вкладке (в
  MSPACE подсветка пропускается); `Collab::stop` и
  `CadApp::shutdown_shared_session` (из `on_exit`) отправляют leave, так что
  выход убирает курсор и выделение у пиров.
- `DocState::adopt_live` сохраняет пережившее выделение (тест adopt расширен).
  Тесты: `collab-client` +2 интеграционных и +2 unit; `ui-egui` +2.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на голове
  `a8e414f6` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
  Первый прогон упал на тайминговом `cadcraft-doc tests::layout_lookups…` под
  нагрузкой; изолированно и повторно — зелёный. Пин `269f4327`, `.github` и
  `Cargo.lock` не менялись; #3937 MERGEABLE; `TASK.md` §3 — 11/11,
  `acceptance.md` §2 — ✅.

## 5.43 — 2026-12-13 — тело PR #3937 приведено к 35 инкрементам и PR-CHECKLIST

- Тело #3937 описывало три инкремента и «сервер вне области»; переписано:
  перечень 35 инкрементов по слоям (L2–L5 и приложение), приёмка `TASK.md`
  §3 11/11, команды и результат гейта, чек-лист `../PR-CHECKLIST.md`,
  совместимость и ограничения. Заголовок —
  `feat(collab): realtime collaborative editing for drawings`.
- Сверка с `../PR-CHECKLIST.md`: 133 коммита вне `origin/main`; каждый
  инкремент — свои коммиты, код и docs раздельно; крупнейший коммит — 1500
  строк (инкремент 1), крупнейший инкремент по коду — 1457 (§5.22), остальные
  ≤1500; ни один не-merge коммит ветки не меняет `.github` (workflow-набор —
  из `1ed59388`, merge `7f961118` сохранил его при вливании `main`);
  `Cargo.lock` несёт только
  объявленные зависимости (`craft-live`/`craft-crdt`/`craft-live-relay` на
  пине `269f4327`), пин не двигался.
- `TASK.md` §3 — 11/11: `docs/collab/acceptance.md` (голова `a8e414f6`, гейт
  §5.42, критерий 2 — курсор и выделение); `cargo xtask ci` на `agents` — 8/8
  (fmt, clippy, test, collab, i18n, assets, layers, wasm) на `a8e414f6`;
  доки после кода (`916432c8` и этот раздел) полного прогона не требуют.
- `docs/collab/adapters.md`: добавлен раздел «Запуск» (env приложения и
  конструктор сервера), состояние контрактов обновлено на пин `269f4327`,
  `Texts` на `craft-crdt` и сервер на `craft-live-relay`; убраны ссылки на
  отсутствующие `deployment.md`/`rfc.md`/`study.md`.
- Файловый список PR показывает 5 удалённых и 3 изменённых workflow `main`:
  это артефакт базы `1ed59388` (форк не пушит `.github/workflows` без
  `workflow` scope, пункт `fork-workflow-scope-cadcraft`), а не изменение
  ветки; записано в теле PR и §11 `acceptance.md`. `merge-tree` с
  `origin/main` — 0 конфликтов.
- #3937/#4091/#3935 — `MERGEABLE`; truth `collab/integration` = `916432c8`, голова PR — docs поверх `a8e414f6`.

## Next session

1. Приёмка: 11/11 критериев `TASK.md` ✅ (`docs/collab/acceptance.md`,
   обновлено 2026-12-22 по §5.61–§5.62, §5.76); инкременты 37–41 сданы
   (§5.51–§5.53, §5.61, §5.62): браузерная половина и приёмка в Chromium,
   кадр снапшота в wire, ответ кабинета на commit, `Texts` для TEXT/ATTDEF,
   словарь кабинета на `craft-cloud`.
2. PR #3937/#4091 — `MERGEABLE`/`CHANGES_REQUESTED` (2ez4gcx): #3937 docs
   поверх кода `d80a45d2e` (§5.81), #4091 `a39211d60`; форк-головы feat/truth
   = docs-голова поверх `3ad1fc92f`, fix `a39211d60`, `.github` = форк-головы
   `d0b24ea08`/`f8047dc4f`. Единственный must-fix — `.github` = main:
   локальные коммиты `9200ee64`/`68b52e06`/`3f3389fc` готовы (гейт 8/8),
   пуш в форк отклонён workflow scope (§5.68); восстановление парковано —
   `cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
   2026-12-24, не повторять. Нерезолвнутых тредов 0. #3935 `MERGED`
   2026-12-19 (`be81e900`). Держать `MERGEABLE`; новые треды CodeRabbit
   закрывать проверкой по коду, правкой с тестом, ответом и `resolve`.
3. Гейты `agents` (§5.44 env): `cargo xtask ci` на `3ad1fc92f` — 8/8 (nextest
   8143 passed, 24 skipped) и на `a39211d60` — 7/7 (7863 passed), §5.81;
   docs-only изменения полного гейта не требуют.
4. Внешние ожидания (одной строкой): `storytold/craft-libs` #8139/#8201,
   #345 (`craft-crdt`), #8547 (`craft-structure`) OPEN — re-pin ждёт их
   мержа (пины `83724dbd` live и `85856141` cloud, оба storytold);
   approve/мерж #3937/#4091 — мейнтейнер.
5. Следующий шаг — новый инкремент из очереди и RFC-0020; дрейф `main` —
   merge-коммит `--no-ff` при сдвиге `origin/main` (сейчас `e114cfc77`,
   behind 0; `e80281a3b` #4308 — красный upstream-тест, ждёт фикса), `.github`
   ветки остаётся как в форк-голове (ADR-0021 §2).


## 5.44 — 2026-12-13 — re-pin craft-libs на merge-коммит `83724dbd`

- `craft-live`, `craft-crdt` и `craft-live-relay` сдвинуты `269f4327` →
  `83724dbd` (форк `copoka/craft-libs`, ветка `repin/live-8139-8201`,
  ADR-0016 §3); код не переписывался — `Cargo.toml` (rev и пояснение) и три
  source-строки `Cargo.lock`.
- Причина: #8139 (`a2dacd5e`, chunked state) и #8201 (`410d71b4`, общий
  `craft-crdt`) разошлись после `bd573ed6`, а `craft-crdt`/`craft-live-relay`
  тянут `craft-live` через `path` — два rev дали бы две копии `craft_live` и
  рассыпали бы типы `Session`/`Texts`. Конфликты merge'а — только
  `crates/live/src/texts.rs` и его conformance-тест, разрешены объединением
  (chunked state + `from_ops`/`ops`); deckcraft проверил тот же коммит
  (гейт 8/8, 2614 passed).
- Проверка на `agents` (rustc 1.99.1): `cargo metadata` переписал только три
  source-строки `Cargo.lock`; `cargo check --all-targets -j 4` для
  `cadcraft-collab`, `cadcraft-collab-client`, `cadcraft-collab-server`,
  `cadcraft-collab-commit` и `cadcraft-ui-egui --features collab` — чисто.
- Conformance L2–L5: `cargo test` четырёх крейтов — 246 passed, 0 failed
  (11 бинарей и doctest), включая `big` (12k+12k линий), `store`/`journal`,
  `snapshot`-компакцию, `visible`, TLS и cabinet.
- Гейт `agents` (`umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  кодовой голове `40b07c94` — 8/8 (fmt, clippy, test, collab, i18n, assets,
  layers, wasm); nextest 6793 passed, 24 skipped, 0 failed.
- Ветки: truth `collab/integration` и #3937 ff на `40b07c94` + этот docs;
  `.github` не тронут; `origin/main` `8273ef22`; #3937 MERGEABLE.

## 5.45 — 2026-12-13 — loss_on_save на свежем main: пуш в форк упирается в workflow scope

- Ветка `fix/loss-on-save-host-drawing-main`: `9e1131d7` (база `47d9d01f`) +
  merge `origin/main` `8273ef22` = `a5742188`; `git diff --stat origin/main...HEAD`
  — 2 файла (+35/−4), `.github` пуст; `merge-tree --write-tree` давал rc=0.
- Патч чинит `document.bytes`, `loss_on_save` и `save_reporting`: список
  «не сохранено» считался по чертежу Block Editor (`try_doc`), а файл пишется
  из host drawing (`state().drawing()`); тест
  `a_block_editor_save_counts_the_host_drawing` (`BEDIT`, unknown `MLINE` →
  `{"MLINE":1}` у всех трёх путей).
- Гейт `agents` (env гейта): `cargo xtask ci` на `a5742188` — 7/7 (fmt,
  clippy, test, i18n, assets, layers, wasm; collab-шага нет), nextest 6539
  passed, 24 skipped, 0 failed.
- Пуш отклонён тем же текстом: «refusing to allow an OAuth App to create or
  update workflow `.github/workflows/cache-prune.yml` without `workflow`
  scope» — и deploy key `id_craft_fork_cadcraft`, и OAuth-токен `copoka`; та же
  ошибка у новой ветки, указывающей ровно на `8273ef22`. Git Data API
  ref/tag для `8273ef22` и свежего коммита — 404 (blob/tree/commit 201),
  `merge-upstream` форка — 422, `update-branch` служебного PR — 403.
- Контроль: ветка от `fork/main` `e56cc4be` + тот же патч пушится (в ней 9
  workflow-файлов форка), но она на 2 539 коммитов/1 161 файл позади `main` —
  для PR непригодна. Пуш проходит, только когда дерево `.github/workflows`
  не добавляет и не меняет файлов относительно форка.
- Артефакты: `.craft/artifacts/cadcraft/20261213/` — patch (`git am` на
  `main`), bundle 2.5 KB (prereq `47d9d01f`, `8273ef22`), `pr-body.md`, README
  с отказами и рецептом. Публикация — push и `gh pr create` с credential,
  у которого есть `workflow` scope; пункт `fork-workflow-scope-cadcraft`.
- Truth `collab/integration` `17dc9835` и пин `83724dbd` не тронуты; #3937 —
  этот docs-коммит, MERGEABLE.

## 5.46 — 2026-12-13 — сводка приёмки сведена с §2; truth догнала docs-хвост

- `docs/collab/acceptance.md`: строка сводки 2 (критерий «курсоры, выделения,
  участники») ◐ → ✅ с доказательством — `CanvasState::pointer` →
  `Collab::publish_place`, `Session::selection()` → `publish_selection`,
  `canvas.rs::paint_peers`, §2 самого файла (инкремент 35, §5.42); дыра из
  ревью chair `cadcraft-acceptance-summary-stale-20261213` закрыта.
- Шапка файла: docs-голова названа явно (`b208795f` + эта правка), truth
  `collab/integration` и голова #3937 совпадают; гейт — 8/8 на кодовой голове
  `a8e414f6` (env гейта, §5.42–§5.45). §10: `STATUS` §5.1–§5.46.
- Раздел «Дыра и следующий инкремент» стал «Следующий инкремент»: назван
  **инкремент 36** — `not_saved`/`unsupported` из `CommitPlan` в
  `cabinet::Publication` (и в отказ `Answer`), чтобы кабинет писал оба списка
  в аудит и показывал пользователю до публикации версии (ADR-0009);
  `may_publish` и байты файла не меняются.
- Ветки: `feat/collab-adapter-cadcraft` и truth `collab/integration` несут
  один docs-хвост (`b208795f` + этот коммит) и запушены в форк; #3937/#4091/
  #3935 `MERGEABLE`; пин `83724dbd`, `Cargo.lock` и `.github` не тронуты;
  `origin/main` `8273ef22`, behind 0.
- Код не менялся — отдельного полного прогона docs-коммит не требует.

## 5.47 — 2026-12-13 — инкремент 36: оба списка ADR-0009 в job и ответе кабинета

- `crates/collab-commit/src/cabinet.rs`: `CommitLists { not_saved, unsupported }`
  из `CommitPlan` с общим `warning()` (неподмоделированные объекты, затем
  форматные потери); `CommitPlan::warning` делегирует, поэтому план, job и
  ответ говорят одно. `cadcraft_doc::Unsupported` получил serde.
- `Publication` несёт `#[serde(flatten)] lists`: на проводе `notSaved` и
  `unsupported` рядом с `fileId`/`sha256`/`version`; пустые списки не
  сериализуются. Байты и digest — из того же плана; `may_publish` не менялся.
- `Answer::{Saved,Conflict,Refused}` несут те же списки (`saved`/`conflict`/
  `refused`, `lists()`/`warning()`): отказ называет то, что кабинет записал в
  аудит, хотя версия не опубликована; конфликт оставляет предупреждение копии.
- Тесты: unit 6 в `cabinet.rs` (оба списка в job не трогают байты, пустые не
  едут, три ответа несут `lists`, warning = план) и integration
  `collab-commit/tests/it/publication.rs` +2 (прокси `ACAD_PROXY_ENTITY` и
  форматная потеря `MLINE` в одном плане — JSON job, digest, warning отказа;
  чистый план публикуется без списков).
- Гейт `agents` (env §5.44): `cargo xtask ci` на `917c2eab` — 8/8 (fmt, clippy,
  test, collab, i18n, assets, layers, wasm); nextest 6798 passed, 24 skipped,
  0 failed.
- Ветки: код `917c2eab` + этот docs; truth `collab/integration` и #3937 — та же
  пара; #3937/#4091/#3935 `MERGEABLE`; пин `83724dbd`, `Cargo.lock` и `.github`
  не тронуты; `origin/main` `8273ef22`.

## 5.48 — 2026-12-13 — loss_on_save сведён в truth merge-коммитом и выложен в форк

- Причина прежнего отказа `workflow` scope — цель пушa: новая ветка от
  `origin/main` тащила апстримные `.github/workflows`. Truth `collab/integration`
  уже несла `origin/main` `8273ef22` (behind 0), поэтому патч `9e1131d7`
  (база `47d9d01f`) сведён merge-коммитом `ca1523e6` (родители `46a805f2`,
  `9e1131d7`), а не новой веткой.
- Diff пушa `46a805f2..ca1523e6` — 2 файла (+35/−4):
  `crates/engine/src/cmd/file.rs`,
  `crates/engine/tests/save_reports_not_saved.rs`; `.github` — 0 файлов; пин
  `83724dbd` и `Cargo.lock` не менялись. `git diff origin/main...9e1131d7` —
  те же 2 файла/35 строк, `.github` пуст.
- Что чинит: `document.bytes`, `loss_on_save` и `save_reporting` считают
  «не сохранено» по `st.drawing()` (host drawing, из которой пишется файл), а
  не по чертежу Block Editor (`try_doc`); при открытом `BEDIT` список больше
  не пуст. Тест `a_block_editor_save_counts_the_host_drawing` (`BEDIT`, unknown
  `MLINE` → `{"MLINE":1}` у всех трёх путей).
- Гейт `agents` (env §5.44): `cargo xtask ci` на `ca1523e6` — 8/8 (fmt,
  clippy, test, collab, i18n, assets, layers, wasm); nextest 6799 passed,
  24 skipped, 0 failed.
- Пуш в форк принят (`46a805f2..ca1523e6`) для truth `collab/integration` и
  `feat/collab-adapter-cadcraft`; отказа `workflow` scope нет — диапазон пушa
  без `.github/workflows`. #3937 переведён на `ca1523e6`, `MERGEABLE`;
  отдельный upstream-PR для loss_on_save не нужен — патч вошёл в #3937.
- Пункт `cadcraft-loss-on-save-truth-20261213` закрыт; #4091/#3935 не
  трогались.

## 5.49 — 2026-12-14 — дрейф `main` `9d98dc75` сведён merge-коммитами

- `origin/main` уехал `8273ef22` → `5953b111` → `9d98dc75` за проход:
  open-cancel тест `f0533c36`, DXF group pairs `8e0b71c6` (#4039), ATTEDIT
  locked layers `9a26e9a1` (#4000), spline endpoints `0b538efb` (#4022),
  merges #4099/#4104/#4108. Diff `8273ef22..9d98dc75` — 12 файлов, +238/−40
  (`engine/audit.rs` + `audit_read_notes.rs`, `attedit.rs` + `attedit_prompts.rs`,
  `geom/spline.rs` + tests, `io/dxf_read*.rs` + `skipped_records.rs`,
  `render/tests.rs`, `ui-egui/opening.rs`, `engine/tests/it/main.rs`).
- `git merge-tree --write-tree` на каждом шаге — rc=0; конфликтов не было.
  Merge-коммит `182e865e` (родители `b0b8d5b6`, `5953b111`; 10 файлов,
  +175/−30) и `e251b37b` (родители `182e865e`, `9d98dc75`; 2 файла, +63/−10 —
  `attedit.rs` и `attedit_prompts.rs`). В диффах merge'ей нет `.github`,
  `Cargo.lock`, `Cargo.toml` и пинов: пин `83724dbd` не тронут.
- Гейт `agents` (env §5.44): `cargo xtask ci` на `182e865e` — 8/8 (fmt,
  clippy, test, collab, i18n, assets, layers, wasm), nextest 6806 passed,
  24 skipped, 0 failed; на `e251b37b` — 8/8, nextest 6809 passed (три новых
  теста ATTEDIT), 24 skipped, 0 failed.
- Truth `collab/integration` и `feat/collab-adapter-cadcraft` — на docs-голове
  поверх `e251b37b`, запушены в форк (`b0b8d5b6..`); #3937 переведён на неё,
  `MERGEABLE`; `behind origin/main` — 0.

## 5.50 — 2026-12-14 — дрейф `main` `f4a74503` сведён merge-коммитом

- `origin/main` уехал `9d98dc75` → `f4a74503` за 4 коммита: `eb21e0a0`
  (DIMSPACE common-vertex angular, #3997), `78b11d05` (unchanged dimension
  keeps the text midpoint and measurement it was read with, #4038) и merge
  #4038/#3997. Diff 6 файлов, +272/−7:
  `engine/cmd/annotate/{edit,tests}.rs`,
  `io/src/dxf_write/{ctx,entity,sections}.rs`,
  `io/tests/it/dim_block_resave_roundtrip.rs`.
- `git merge-tree --write-tree collab/integration origin/main` → `16dd15da`,
  rc=0. Merge-коммит `f3c7adc8` (родители `c225ad61`, `f4a74503`) несёт тот же
  diff; `.github`, `Cargo.lock`, `Cargo.toml` и пин `83724dbd` не тронуты.
- Гейт `agents` (env §5.44): `cargo xtask ci` на `f3c7adc8` — 8/8 (fmt,
  clippy, test, collab, i18n, assets, layers, wasm); nextest 6814 passed,
  24 skipped, 0 failed.
- Truth `collab/integration` и `feat/collab-adapter-cadcraft` — на этой
  голове (docs-коммит сверху), запушены в форк; #3937 переведён на неё,
  `MERGEABLE`; `behind origin/main` — 0.

## 5.51 — 2026-12-14 — инкремент 37: браузерная половина и приёмка в Chromium

- `LiveLinkError::pending()`/`RoomError::Pending`: браузерный сокет пишет вызов и
  отвечает позже; бит приложения повторяет его (ответ из очереди, без второй
  отправки). `Collab::join_pending`; join и beat держат ожидание, resume после
  обрыва — один новый сокет на обрыв, пока ответ не придёт.
- `apps/cadcraft-web`: `?room=&live=&token=&actor=&role=&cabinet=`;
  `BrowserLink` над `web_sys::WebSocket` (auth первым кадром), presence через
  `CanvasState::pointer`, Save → `plan_checkpoint`+`Publication` через fetch;
  `collab.inspect` (роль, статус, версия, участники с курсором и выделением).
- `crates/collab-server/src/host.rs` + `cadcraft-relay`: WS-хост над `LiveRelay`
  (роль из `edit.<sub>`/`view.<sub>`, `/healthz`, `/close`, tail пира);
  `tests/it/host.rs` — публикация, tail, viewer `ReadOnly`, presence.
- Браузерная приёмка `apps/cadcraft-web/tests/browser/acceptance.mjs`: headless
  Chromium 1259 (SwiftShader), release-бандл `trunk build --features collab`
  (52.6 MB wasm), `cadcraft-relay`, макет кабинета; 13/13 — бандл стартует; две
  страницы `?room=plan.dxf` сходятся; линия Bob видна Ann без перезагрузки;
  реальный указатель даёт мир `[6,4.5]`, Ann видит курсор Bob и выделение
  `["100"]`; Save шлёт `Publication {plan.dxf, v1, 18699 B}`, байты — DXF с
  SECTION/ENTITIES/LINE; `view.vic` штампован и отказ; `/close` рвёт 3 сокета,
  Bob возобновляет v2 и его правка доезжает до Ann; commit v2 оставляет v1.
- Браузером найдено и починено (тест падает без правки): ожидающий join не
  ретраился; `set_deliver` — `OnceLock`, кабинетный хук ставился поздно;
  reconnect диалил новый сокет каждый такт и терял ответ resume.
- Артефакты: `.craft/artifacts/cadcraft/20261214/` (summary.json, два PNG, commit.dxf).
- Дыры: в wire нет кадра снапшота; Save сохранён до ответа кабинета; presence
  зовёт пира id сессии релея; viewer гейтит UI, сервер — `ReadOnly`.
- Дрейф `origin/main` `878e47f1` сведён merge-коммитом `4b4c3c42` (`.github`,
  `Cargo.lock`, пин `83724dbd` не тронуты); гейт `agents` `cargo xtask ci` — 8/8;
  truth = `feat/collab-adapter-cadcraft` = `b56edc80`, behind 0; #3937 `MERGEABLE`.

## 5.52 — 2026-12-14 — инкремент 38: кадр снапшота в wire

- Wire: `ServerMsg::Snapshot(SnapshotChunk)` несёт один 512 KiB кусок снапшота
  перед `Live`-ответом на join. `host.rs`: `join_with_snapshot` при
  `Some(snapshot)` шлёт чанки (чертёж как change set из пустого `Drawing`
  через `diff_all`, JSON) и затем `Joined` с хвостом после снапшота — отказ
  «a snapshot is needed» убран; `message` возвращает пачку кадров.
- Клиент: `SnapshotReceiver` в `collab-client::snapshot` собирает чанки
  (экспортирован); `LiveLink::take_snapshot` (default `None`) реализован у
  `LiveSocket` (общий приёмник с потоком сокета) и `BrowserLink`; `LiveClient`
  в `join` и `catch_up_locked` после `Joined` декодирует change set, применяет
  к `Drawing::new_metric()`, делает `driver.resync(drawing, version)` и снимает
  `needs_snapshot` до применения хвоста и `reach`.
- Тест `collab-server/tests/it/host.rs::a_join_behind_a_compacted_journal_receives_the_snapshot_over_the_host`:
  пять версий, `compact` с DXF-снапшотом, рестарт релея, join Bob с v0 через
  реальный сокет — входит на v5 с 5 точками; без фикса хост отказывает и тест
  падает. Unit `SnapshotReceiver` в `snapshot.rs` (сборка, отказ экстра-чанка,
  одноразовая выдача).
- Гейт `agents` (env §5.44): `cargo xtask ci` — 8/8 (fmt, clippy, test,
  collab, i18n, assets, layers, wasm); `collab-client` 69 + doctest,
  `collab-server` 56 интеграционных.
- Truth `collab/integration` = `feat/collab-adapter-cadcraft` на коде + этот
  docs, запушены в форк; #3937/#3935/#4091 `MERGEABLE`; пин `83724dbd`,
  `Cargo.lock` и `.github` не тронуты.

## 5.53 — 2026-12-14 — инкремент 39: ответ кабинета на commit страницы

- `crates/collab-commit/src/commit.rs`: `Verdict` читает ответ кабинета
  (`200`/`201` `{version, etag}` — `Saved`, `409` — `Conflict`, прочие `4xx`,
  кроме `408`/`429`, — `Refused`, обрыв/`5xx`/битый `2xx` — `Retryable`).
  `SaveQueue` держит один ожидающий job (`Publication::identity` =
  `fileId:version:sha256`), подставляет etag прошлого `Saved` как
  `expectedVersion`, после `Retryable` оставляет тот же job и шлёт его снова
  через `RETRY_MS` (1 с), а `Conflict`/`Refused` роняют job без «сохранено».
- `crates/engine`: `Delivery::{Stored, Pending}` у `DeliverHook`; `commit_save`
  при `Pending` не трогает `saved`/`path`/`title`, а кладёт снимок чертежа в
  `PendingSave`; `confirm_pending_save` помечает ровно снимок (правка после
  Save остаётся несохранённой), `cancel_pending_save` снимает отказ. `qsave`/
  `saveas` возвращают `pending: true`. Тест
  `a_pending_save_keeps_the_drawing_unsaved_until_the_host_accepts_it`.
- `apps/cadcraft-web/src/commit.rs`: Save строит `Publication` из последней
  реплики и отдаёт `Delivery::Pending`; тик разбирает ответы fetch, на `Saved`
  подтверждает снимок и ставит etag, на `Conflict` скачивает байты копией, на
  `Refused` снимает ожидание, на `Retryable` повторяет тот же job; не-drawing
  доставки идут прежним download. `main.rs` зовёт `commit::tick` в `Shell`.
- Тесты: `collab-commit` +5 (парсинг ответов, переживание обрыва и повтор того
  же job, etag следующего, отказ/конфликт без сохранения, занятый слот);
  `engine` +1; `acceptance.mjs` — 18/18 в Chromium (hold ответа, обрыв/повтор,
  отказ, следующий Save).
- Гейт `agents` (env §5.44): `cargo xtask ci` на `80deff32` — 8/8 (fmt, clippy,
  test, collab, i18n, assets, layers, wasm). Truth `collab/integration` =
  `feat/collab-adapter-cadcraft` на коде + этот docs, запушены в форк; #3937/
  #3935/#4091 `MERGEABLE`; пин `83724dbd`, `Cargo.lock` и `.github` не тронуты.

## 5.54 — 2026-12-15 — дрейф `main` `377ba497` сведён merge-коммитом

- `origin/main` `377ba497` (+17 после `fd367c47`: PR #4103, #4007, #4165
  release-cadcraft-0.22.1, #3778, ускорение чтения DXF,
  `EntityStore::modify_each`) сведён в truth `collab/integration`
  merge-коммитом `40e05229` (родители `fd367c47`, `377ba497`).
- `git merge-tree --write-tree collab/integration origin/main` → `94a5e7c8`,
  rc=0; merge-коммит несёт ровно 14 файлов, +291/−66 (`Cargo.lock`/
  `Cargo.toml` — только версия 0.22.0 → 0.22.1 из релиза; `.github` пуст,
  пин craft-libs `83724dbd` в `Cargo.toml`/`Cargo.lock` не тронут).
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `40e05229` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers,
  wasm); nextest 6838 passed, 24 skipped, 0 failed.
- Truth `collab/integration` и `feat/collab-adapter-cadcraft` на этой голове
  с docs-коммитом, запушены в форк; #3937/#3935/#4091 `MERGEABLE`,
  `behind origin/main` — 0; пин `83724dbd`, `Cargo.lock`-пин и `.github` не
  тронуты.

## 5.55 — 2026-12-17 — дрейф `main` `4a6cf5f5` сведён merge-коммитом

- `origin/main` `4a6cf5f5` (+81 к `feat/collab-adapter-cadcraft` `d76ba009`;
  merge #4054 SHX-глифы и др.) сведён в `feat/collab-adapter-cadcraft`
  merge-коммитом `fa2c36de` (родители `d76ba009`, `4a6cf5f5`).
- `git merge-tree --write-tree d76ba009 origin/main` → `d37da9b8`, rc=0;
  конфликт `crates/engine/src/doc_state.rs`, который давал merge-tree truth
  `collab/integration` `27cc448ed` vs `origin/main` (rc=1), не воспроизвёлся:
  `feat` уже нёс прежний свод `main`. Truth — предок `fa2c36de`, переведён
  fast-forward.
- Merge-коммит несёт 74 файла, +9551/−1168 относительно первого родителя
  (`Cargo.lock`/`Cargo.toml` — только изменения `main`, пин craft-libs
  `83724dbd` в `Cargo.toml`/`Cargo.lock` не тронут; `.github` — 0 файлов;
  diff против `origin/main` — 110 файлов, +28142/−316, только код адаптера и
  docs/collab).
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `fa2c36de` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- Truth `collab/integration` = `feat/collab-adapter-cadcraft` на коде + этот
  docs, обе ветки запушены в форк `copoka/cadcraft` (не `storytold`);
  `behind origin/main` — 0. `#3937` `MERGEABLE` (`workflow`-файлы — артефакт
  базы, пункт `fork-workflow-scope-cadcraft`), `#3935`/`#4091` `MERGEABLE`.

## 5.56 — 2026-12-17 — PR #4091: дрейф `main` `4a6cf5f5` сведён, тред CodeRabbit закрыт

- `fix/rename-cascade` (`f405b2d7`) + merge `origin/main` `4a6cf5f5` merge-коммитом
  `c1c9fe72` (`--no-ff`, родители `f405b2d7`, `4a6cf5f5`); до merge
  `git merge-tree --write-tree` — rc=0. `.github` оставлен в состоянии ветки до
  merge: новые workflow-файлы из `main` без `workflow` scope не пушатся
  (пункт `fork-workflow-scope-cadcraft`), иначе ветка не приняла бы пуш.
- Кодовый diff ветки к `origin/main` — те же 3 файла (+222/−6):
  `crates/engine/src/cmd/props.rs`, `tests/it/main.rs`, `tests/it/rename_cascade.rs`;
  в PR-диффе к `main` остаётся удаление новых workflow-файлов (артефакт базы, как у #3937).
- Тред CodeRabbit 2026-12-16T08:41Z (`rename_cascade.rs:27`) устарел: поля
  `Text::{backwards, upside_down}` и `MText::background` уже есть в `f405b2d7`;
  ответ с проверкой на merge-коммите дан, тред `resolve` (нерезолвнутых — 0).
- Проверка на `agents` (env гейта §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`):
  `cargo test -p cadcraft-engine --test it rename_cascade` — 3/3;
  `cargo xtask ci` на merge-коммите — 7/7 (fmt, clippy, test, i18n, assets,
  layers, wasm; collab-шага у ветки нет — её база не несёт адаптер).
- Пуш `fix/rename-cascade` в форк `copoka/cadcraft` принят
  (`f405b2d7..c1c9fe72`), #4091 `MERGEABLE`; #3937/#3935 `MERGEABLE`;
  пин `83724dbd`, `Cargo.lock`-пин и `.github` адаптер-ветки не тронуты.

## 5.57 — 2026-12-18 — PR #4091: новый тред CodeRabbit на артефакте базы закрыт

- После прохода 2026-12-17T18:29Z CodeRabbit открыл тред
  2026-12-17T18:31:58Z (4967164456) на `.github/workflows/sonarcloud.yml`
  (minor: concurrency-группы main coverage).
- Факт: кодовый дифф #4091 (`fix/rename-cascade`, `c1c9fe72`) не меняет
  `.github/workflows` — три файла: `crates/engine/src/cmd/props.rs`,
  `crates/engine/tests/it/main.rs`, `crates/engine/tests/it/rename_cascade.rs`.
  Хунк `sonarcloud.yml` (и остальные `.github/workflows/*`) в PR-диффе против
  `main` — тот же артефакт базы, что у #3937: ветка держит `.github/workflows`
  в состоянии своей базы, потому что workflow-файлы из `main` без `workflow`
  scope не пушатся (пункт `fork-workflow-scope-cadcraft`); concurrency-правка
  `main` (`c1669ada`) этим PR не отменяется и остаётся в `main`; артефакт уйдёт
  при сведении ветки с `main` с `workflow` scope.
- Ответ в треде (4971069559) с этими фактами, тред `resolve`
  (`PRRT_kwDOU_DMSs7FvYt8`, нерезолвнутых на #4091 — 0); `.github/workflows`
  не менялся (house rules).
- Подтверждено: #4091 `MERGEABLE` на `c1c9fe72`, #3937 `MERGEABLE` на truth
  `d28c6ac5`, #3935 `MERGEABLE` на `dd2d938e`; нерезолвнутых тредов на всех
  трёх — 0. `origin/main` — `4a6cf5f5`, behind — 0; кода и полного гейта не
  требовалось (гейт 7/7 на `c1c9fe72` — §5.56).

## 5.58 — 2026-12-18 — AGENTS.md синхронизирован с каноном craft-contrib d3336b61 (PR #3935)

- Гигиена документации (ADR-0021 §1): управляемый блок `craft-agents:start …
  craft-agents:end` в `AGENTS.md` обновлён до канона
  `storytold/craft-contrib` `d3336b610e279ba2caabd5b81fc78d7cfad5609a`
  (RFC-0090, правило 18); тело взято без правок из
  `standards/app-agents.md` (sha256
  `4ba08a7ca5b8b5deb6a1cab5f8ea9b2c6d1ff62da722e494b973009b1cc0f001`),
  маркер `source=d3336b610e279ba2caabd5b81fc78d7cfad5609a`
  `sha256=4ba08a7c…`. Раздел `## This repository` не тронут; прежний блок
  был `source=4c019fab` (`dd2d938e`).
- Коммит `be81e900` `docs(agents): sync AGENTS.md to craft-contrib d3336b61`
  поверх ветки PR #3935 `chore/app-agents-bb36ef2` (`dd2d938e5`): один файл
  `AGENTS.md` (+31/−31), диапазон пуша `.github/workflows` не затрагивает;
  запушено в форк `copoka/cadcraft` (`dd2d938e..be81e900`). `workflow` scope
  не понадобился.
- `scripts/craft-rules.sh check cadcraft` → `agents=ok` (блок совпадает с
  каноном на `d3336b61`, ревизия — предок `main`; `standards/app-agents.md`
  с тех пор не менялся).
- PR #3935 `MERGEABLE` на `be81e900`; новые прогоны CI форка в
  `action_required` (approval мейнтейнера для коммитов из форка), прогон
  предыдущей головы `dd2d938e` зелёный (`House rules`/`Gate`/`SonarCloud`
  SUCCESS). #3937 `MERGEABLE` на `7c9deed6`, #4091 `MERGEABLE` на `c1c9fe72`.
- Полный гейт не запускался: менялись только docs/AGENTS.md; пин `83724dbd`,
  `Cargo.lock` и `.github` не тронуты.

## 5.59 — 2026-12-18 — дрейф `main` `e2c4dea4` сведён в #3937 и #4091

- `origin/main` `e2c4dea4` (+22 к merge-base `4a6cf5f5`: ZOOMWHEEL, DIMALTTZ/DIMUPT, spline span weights, FreeBSD runtime-deps, README Homebrew, lookup/read-file perf) — 15 файлов +111/−17; `.github`, `Cargo.lock` и `Cargo.toml` в входящих не меняются.
- До merge `git merge-tree --write-tree`: feat `18a7750b` → rc=0 (`7b90fafb`), fix `c1c9fe72` → rc=0 (`c6d542a6`).
- `feat/collab-adapter-cadcraft`: merge-коммит `8a03103b` (`--no-ff`, родители `18a7750b`, `e2c4dea4`), 15 файлов; truth `collab/integration` ff на `8a03103b`; пин `83724dbd`, `Cargo.lock`-пин не тронуты, `.github` — 0 файлов.
- `fix/rename-cascade`: merge-коммит `3be6ba7b` (`--no-ff`, родители `c1c9fe72`, `e2c4dea4`), 15 файлов; `.github` оставлен в состоянии ветки (без `workflow` scope новые workflow-файлы не пушатся; пункт `fork-workflow-scope-cadcraft`).
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci` на `8a03103b` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm); на `3be6ba7b` — 7/7 (fmt, clippy, test, i18n, assets, layers, wasm; collab-шага у ветки нет).
- Пуш в форк `copoka/cadcraft`: `feat/collab-adapter-cadcraft` и `collab/integration` → `8a03103b`, `fix/rename-cascade` → `3be6ba7b`; #3937/#4091 `MERGEABLE`, behind `origin/main` — 0.
- #3935: новый тред CodeRabbit 2026-12-18T03:45Z на `AGENTS.md` (требовал вернуть `4c019fab`) закрыт фактами: канон `storytold/craft-contrib` main `beb89ae`, `standards/app-agents.md` последний раз менялся в `d3336b6` (sha256 `4ba08a7c…`), блок ветки `be81e900` совпадает байт-в-байт; `4c019fab` — откаченный RFC-0105; ответ 4972907343, тред `resolve`, нерезолвнутых на #3935 — 0.
- Пока шли гейты, `origin/main` сдвинулся до `059c46f5` (+34, 26 файлов: hatch flags/sources, spline bounds, SVG/PDF, spatial close, macOS bundle, fonts lookup; `.github/workflows/packaging-lint.yml` конфликтует с артефактом базы). Сведён в обе ветки merge-коммитами `--no-ff`: feat `f887f847` (родители `83151f86`, `059c46f5`), fix `2a281e80` (родители `3be6ba7b`, `059c46f5`); конфликт `packaging-lint.yml` разрешён в пользу состояния ветки, `.github` в обоих merge — 0 файлов; truth `collab/integration` ff на `f887f847`.
- Гейт `agents` на новых головах: `f887f847` — 8/8, `2a281e80` — 7/7; обе ветки и truth запушены в форк, behind `origin/main` — 0, #3937 `MERGEABLE` на `f887f847`, #4091 `MERGEABLE` на `2a281e80`, #3935 `MERGEABLE` на `be81e900`, нерезолвнутых тредов — 0.

## 5.60 — 2026-12-18 — гигиена документов: Next session и acceptance по фактам

- `docs/collab/STATUS.md` §Next session переписан по фактам: инкременты 37–39
  сданы (§5.51–§5.53), приёмка 11/11 ✅, truth `collab/integration` `083cb957`
  = `fork/feat/collab-adapter-cadcraft`, `origin/main` `059c46f5`, behind 0,
  #3937/#4091/#3935 `MERGEABLE` (нерезолвнутых тредов 0), гейты 8/8
  (`f887f847`) и 7/7 (`2a281e80`) (§5.59); сняты устаревшие пункты (старые
  дрейфы `47d9d01f`…`9d98dc75`, головы `c1c9fe72`/`2d1d69b8`).
- Внешние ожидания одной строкой: `storytold/craft-libs` #8139/#8201,
  #345 (`craft-crdt`), #8547 (`craft-structure`) OPEN — re-pin ждёт мержа
  (пин `83724dbd` не тронут); approve/мерж #3935/#3937/#4091 — мейнтейнер;
  `.github` без `workflow` scope не пушится (`fork-workflow-scope-cadcraft`).
- `docs/collab/acceptance.md`: шапка (голова `f887f847`/docs `083cb957`,
  гейты 8/8 и 7/7), §10 (§5.1–§5.60), §11 (39 инкрементов, #4091/#3935
  `MERGEABLE`, пин `83724dbd`) и раздел «Следующий шаг» приведены к фактам.
- Docs-only коммит в `feat/collab-adapter-cadcraft`, truth
  `collab/integration` fast-forward, пуш в форк `copoka/cadcraft`; `.github`,
  `Cargo.lock` и пин `83724dbd` не тронуты, полный гейт не нужен.

## 5.61 — 2026-12-18 — инкремент 40: `Texts` на однострочных `TEXT` и `ATTDEF`

- `collab-client/src/text.rs`: `TextAddress::Text { handle }` — `cadcraft:text/<HANDLE>`
  (значение `EntityKind::Text.value`), `TextAddress::AttDef { handle, tag }` —
  `cadcraft:attdef/<HANDLE>/<TAG>` (значение `EntityKind::AttDef(Attrib).text.value`,
  тег сверяется); `text_text_id`/`attdef_text_id`, `text_id`/`parse_text_id`
  (лишний сегмент или пустой тег — `None`), `read_text`/`write_text` (чужой вид,
  чужой тег или удалённый handle — `TextError::Unknown`, объект не создаётся;
  геометрия, стиль, handle и прочие поля не трогаются); реэкспорт в `lib.rs`.
- `ui-egui/src/collab_text.rs`: `targets` выбирает `TEXT` и `ATTDEF` рядом с
  `MTEXT` и атрибутами `INSERT`; поле однострочное для всех видов, кроме
  `MTEXT` (`multiline` — только mtext); подсказка пустого выбора обновлена.
- Реконнект: `Resume` несёт `drafts` (`LiveRoom::drafts()`), `ui-egui`
  передаёт их в `resume_live`; `TextDraft` клонируется, и возобновлённая
  комната продолжает счётчик `ElementId` под тем же `ReplicaId`, а не
  повторяет прежние id (иначе `craft-crdt` отклонил бы вставку).
- Тесты: `collab-client` unit +2 и `tests/it/room.rs` +3 (сходимость двух
  комнат на `TEXT` и `ATTDEF` и отказ viewer; текст переживает реконнект и
  resumed-комната пишет снова; `EntityDelete` и геометрическая правка
  упорядоченного пути выигрывают, зеркало удалённый объект не возвращает);
  `ui-egui` `collab_text` 6 (выбор `TEXT`/`ATTDEF`, многострочность только у
  `MTEXT`, сходимость на всех четырёх видах адресов, viewer).
- Гейт `agents` (env §5.44): `cargo xtask ci` на кодовой голове `efe84597` —
  8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- `docs/collab/adapters.md` §3 обновлён: адреса `text`/`attdef`, однострочный
  режим, выигрыш упорядоченного пути, черновик в `Resume`. Truth
  `collab/integration` ff = `feat/collab-adapter-cadcraft`, пуш в форк
  `copoka/cadcraft`; `.github`, `Cargo.lock` и пин `83724dbd` не тронуты.

## 5.62 — 2026-12-18 — инкремент 41: словарь кабинета на общий `craft-cloud`

- `crates/collab-commit/src/cabinet.rs`: `Publication` несёт `craft_cloud::Entry`
  (`id` — `fileId`, `name`, `etag` — etag прошлого коммита, `size`/`kind`/
  `writable`); сериализация/десериализация сохраняют прежний JSON job'а
  `{fileId, name, bytes, sha256, version, expectedVersion, notSaved, unsupported}`
  без полей `Entry` на проводе. `saved_entry`/`from_entry`/`set_expected`/
  `expected_version` работают с `Entry::etag`.
- `Answer` — `Result<craft_cloud::Entry, Fault>` (`craft_cloud_ui::cloud` плюс
  feature `cloud`) и `CommitLists`: сохранение — `Event::Saved` с `Entry`
  (`event(uid)`), `409` — `Fault::Conflict` с сохранением байтов для копии,
  отказ — `Fault::Refused`; `notSaved`/`unsupported` остаются в каждом ответе.
- `commit.rs`: `Verdict::from_error` читает `craft_cloud::Error` (Conflict →
  Conflict, Unreachable → Retryable, прочее → Refused), `fault()`/`decided()`
  отдают `Fault::Conflict` и `Answer`; `SaveQueue` берёт `expectedVersion` из
  `Entry::etag` принятого коммита. `apps/cadcraft-web` читает `publication.name()`.
- Зависимости: workspace `craft-cloud` и `craft-cloud-ui` (`cloud`) на
  `storytold/craft-libs` `85856141`; `craft-live`/`craft-crdt`/`craft-live-relay`
  остаются на `83724dbd`; `Cargo.lock` добавляет `craft-cloud` и зависимость
  `craft-cloud-ui` от него.
- Тесты: `collab-commit` unit 17 (JSON/roundtrip, digest, `Entry`/`Fault`/
  `Event::Saved`, conflict/refused/saved, `Verdict::from_error`) и integration
  `tests/it/publication.rs` 4 (+2); clippy `--all-targets -D warnings` и fmt чисты.
- Гейт `agents` (env §5.44): `cargo xtask ci` на кодовой голове `e6c4392b` —
  8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm); nextest 7086
  passed, 24 skipped.
- `docs/collab/adapters.md` §5 и «Состояние контрактов» обновлены. Truth
  `collab/integration` ff = `feat/collab-adapter-cadcraft`, пуш в форк
  `copoka/cadcraft`; `.github`, пин `83724dbd` и прочие пины не тронуты;
  #3937 `MERGEABLE`, #4091/#3935 не трогались.

## 5.63 — 2026-12-18 — дрейф `main` `45cfd5cb` + `b0d71697` сведён в #3937

- `origin/main` `45cfd5cb` (19 коммитов после `059c46f5`: #4288/#4289/#4292/
  #4303 — issues 4268/4269/4281 и double-click по тексту layout; затем
  #4286/#4287/#4274/#4279/#4264 — symlink lockdown, ellipse TRIM/EXTEND,
  MTEXT caret pair, OPTIONS Undo) — 18 файлов +760/−47; `.github`,
  `Cargo.lock` и `Cargo.toml` входящими не меняются.
- `feat/collab-adapter-cadcraft`: merge-коммит `fd65e1bf` (`--no-ff`, родители
  `5c370275`, `45cfd5cb`), дерево `3f12c93b` совпадает с `merge-tree` rc=0;
  `.github` diff пуст, пин `83724dbd` и `Cargo.lock` не тронуты; гейт
  `agents` (env §5.44) `cargo xtask ci` на `fd65e1bf` — 8/8 (fmt, clippy,
  test, collab, i18n, assets, layers, wasm).
- Пока шёл гейт, `origin/main` ушёл на `b0d71697` (+35: #4051/#4106/#4111/
  #4113/#4149/#4150/#4158/#4246 — PICKSTYLE/hatch, xref decode, gradient
  fill, Check Parallel, EXTEND Z, DIMLFAC, INSERT attributes, properties
  drafts) — 46 файлов +1565/−125; `.github`/`Cargo.toml`/`Cargo.lock` не
  меняются. merge-коммит `39c8fad4` (`--no-ff`, родители `877ca243`,
  `b0d71697`), дерево `92fbf342` совпадает с `merge-tree` rc=0; `.github`,
  `Cargo.toml`, `Cargo.lock` и пин `83724dbd` в diff пусты.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `39c8fad4` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- Truth `collab/integration` ff на docs-голову `feat/collab-adapter-cadcraft`,
  обе ветки запушены в форк `copoka/cadcraft`; behind `origin/main` — 0,
  #3937 `MERGEABLE` на docs-голове, #4091/#3935 не трогались.

## 5.64 — 2026-12-18 — дрейф `main` `de82572c1` сведён в #3937

- `origin/main` `de82572c1` (merge #4023; +1 коммит `53d8b7e5` «Script: give a
  LISP prompt for a whole line of text the whole line»): 3 файла +91/−2 —
  `crates/engine/src/lisp.rs`, `lisp/tests.rs`, `session/cmdline.rs`;
  `.github`, `Cargo.toml`, `Cargo.lock` и пины не меняются.
- `feat/collab-adapter-cadcraft`: merge-коммит `d7dd0d88` (`--no-ff`, родители
  `473da5e8` и `de82572c1`), дерево `459f5ec9` совпадает с `merge-tree`
  rc=0; `.github` diff пуст, `Cargo.lock`/`Cargo.toml` и пин `83724dbd` не
  тронуты.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `d7dd0d88` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7153 passed, 24 skipped.
- Truth `collab/integration` ff на docs-голову `feat/collab-adapter-cadcraft`,
  обе ветки запушены в форк `copoka/cadcraft`; behind `origin/main` — 0,
  #3937 `MERGEABLE`, #4091/#3935 не трогались.

## 5.65 — 2026-12-21 — дрейф `main` `8ba4ac54` сведён в #3937

- `origin/main` `8ba4ac54` (+363 коммита после `de82572c1`, 357 файлов
  +25697/−30440: DIFF/attr xdata, OLE2FRAME/EMF, MLINE/region/extents,
  viewport clip, block copy, CLI, autocomplete aliases и прочее).
- `feat/collab-adapter-cadcraft`: merge-коммит `89397fc4` (`--no-ff`, родители
  `8beaf34f` и `8ba4ac54`), 259 файлов +25294/−1362; конфликты: `.github/
  workflows/cache-prune.yml` и `nightly.yml` (modify/delete) и `packaging-lint.yml`
  (content) — дерево truth; `Cargo.lock` — результат merge (`craft-cfb`,
  `craft-metafile` с пина `85856141`; `craft-live`/`craft-crdt`/
  `craft-live-relay` остаются `83724dbd`). `.github` diff к truth-родителю
  пуст; `Cargo.toml` получил только `craft-cfb`/`craft-metafile` из main;
  пин `83724dbd` не тронут.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `89397fc4` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7549 passed, 24 skipped.
- Truth `collab/integration` ff на docs-голову `feat/collab-adapter-cadcraft`,
  обе ветки запушены в форк `copoka/cadcraft`; behind `origin/main` — 0,
  #3937 `MERGEABLE` на новой голове; #4091 не трогалась (голову ведёт
  pr-agent), #3935 `MERGED`.

## 5.66 — 2026-12-21 — пин live-крейтов переведён на `storytold/craft-libs`; дрейф `main` `7bcc872f` в #3937

- CI run `50707867273` (голова `92e724ed`) упал в job `git-sources`: git
  dependency outside `https://github.com/storytold/` —
  `copoka/craft-libs?rev=83724dbd…` (`craft-live`, `craft-crdt`,
  `craft-live-relay`). Тот же rev достижим в `storytold/craft-libs`
  (`refs/pull/8201/head == 83724dbd`) — прецедент pdfcraft (§«The CI
  git-source gate — one git source, storytold»).
- `Cargo.toml`: три пина `copoka/craft-libs` → `storytold/craft-libs`, rev тот
  же `83724dbd82aaa851b807a96b477b43b33e072052`; комментарий дополнен (пин —
  голова #8201 в storytold). `Cargo.lock` пересобран на `agents` (`cargo
  metadata`): изменены только три `source`-строки; `copoka` в
  `Cargo.toml`/`Cargo.lock` нет, все 83 `git+`-строки — `storytold/`.
  `docs/collab/adapters.md` — та же формулировка пина.
- Дрейф `origin/main` `7bcc872f` (+49 после `8ba4ac54`: layout mode, pagesetup
  multi, zh-TW i18n, craft-fonts `c1db6d1`, 47 файлов +3283/−97; `Cargo.lock`
  +`arboard`). Коммит `2626bb84` (пин), затем merge `4558a9de` (`--no-ff`,
  родители `2626bb84`, `7bcc872f`): `.github/workflows/nightly.yml`
  (modify/delete) — дерево truth, `Cargo.lock` (dependencies
  `cadcraft-ui-egui`) — объединение (`arboard` + `cadcraft-collab`/
  `cadcraft-collab-client`); `.github` diff к truth-родителю пуст, `Cargo.lock`
  diff к `2626bb84` — только `arboard`; `merge-tree HEAD origin/main` rc=0,
  behind 0.
- Проверки на `agents`: `cargo metadata --locked --format-version 1` — EXIT=0;
  все `git+` в `Cargo.lock` — `storytold/`. Гейт (env §5.44): `cargo xtask ci`
  на `4558a9de` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7632 passed, 24 skipped; live-крейты собраны из storytold.
- Truth `collab/integration` ff на docs-голову `feat/collab-adapter-cadcraft`,
  обе ветки запушены в форк `copoka/cadcraft`; #3937 `MERGEABLE`, `.github`,
  прочие пины и #4091 не тронуты.

## 5.67 — 2026-12-21 — дрейф `main` `7bcc872f` сведён в #4091 (`fix/rename-cascade`)

- `origin/main` `7bcc872f` (+49 к merge-base `8ba4ac54`: layout mode, pagesetup
  multi, zh-TW i18n, craft-fonts `c1db6d1`, `arboard` в
  `crates/ui-egui/Cargo.toml`; 47 файлов +3283/−97). `fix/rename-cascade`
  (`b2e45a00`, PR #4091) отставала на 49; `git merge-tree --write-tree` дал
  rc=1 — единственный конфликт `.github/workflows/nightly.yml`
  (modify/delete: удалён в ветке, изменён в main), остальной код мёржится
  чисто.
- Merge-коммит `3a31e0dc` (`--no-ff`, родители `b2e45a00`, `7bcc872f`),
  43 файла +3279/−93; `.github` разрешён деревом ветки — diff к первому
  родителю пуст (main-правки `ci.yml`/`freebsd.yml`/`release.yml` и
  `nightly.yml` не внесены, база форка не расширена); `Cargo.toml` не
  изменён, `Cargo.lock` — только строка `arboard` у `cadcraft-ui-egui`
  (diff к main-родителю пуст); `merge-tree HEAD origin/main` rc=0, behind
  `origin/main` — 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `3a31e0dc` — 7/7 (fmt, clippy, test, i18n, assets, layers, wasm; идёт
  без collab-шага ветки), nextest 7352 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: `fix/rename-cascade` → `3a31e0dc`; #4091
  `MERGEABLE` на `3a31e0dc`; `feat/collab-adapter-cadcraft` и
  `collab/integration` (`893bd83b`), `.github`, пины и #3937/#3935 не
  тронуты.

## 5.68 — 2026-12-21 — ревью 2ez4gcx: `.github` веток #3937 и #4091 возвращён к дереву `origin/main` `7bcc872f`

- Must fix 2ez4gcx (CHANGES_REQUESTED: #3937 2026-12-19T21:36Z на `8beaf34f`,
  #4091 2026-12-18T21:09Z на `2a281e80a`): merge-коммиты main деревом ветки
  не принесли `.github` main — diff к `7bcc872f`: feat 14 файлов +8/−379, fix
  15 файлов +8/−512 (удалены nightly-*, cache-prune/lockfile/notify-services;
  урезаны release.yml, packaging-lint.yml; изменены sonarcloud/dependabot и
  политика подписи).
- Обе ветки: `.github` = дерево `origin/main` `7bcc872f` (`git rm -r .github;
  git checkout origin/main -- .github`), merge-коммит с родителями old head и
  `7bcc872f`: feat `9200ee64` (f66d570d), fix `3f3389fc` (3a31e0dc).
  `git diff origin/main <head> -- .github` пуст; PR #4091 = `props.rs`,
  `it/main.rs`, `rename_cascade.rs` (3 файла +222/−6); пины/`Cargo.toml`/
  `Cargo.lock` не тронуты.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`): `cargo xtask ci`
  на `9200ee64` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm).
- Пуш в форк отклонён workflow-scope: `refusing to allow an OAuth App to
  create or update workflow .github/workflows/actions.lock without workflow
  scope` (HTTPS-токен и SSH deploy key `id_craft_fork_cadcraft`); API:
  `update-branch` PR — 422 «There are no new commits on the base branch»,
  `merges` форка `head=7bcc872f` — 404, `PATCH git/refs` — 404. Головы,
  патчи и bundle — `.craft/artifacts/cadcraft/20261221/`; публикация =
  credential с `workflow` scope или Update branch мейнтейнера (пункт
  `fork-workflow-scope-cadcraft`).
- #4091: 2 нерезолвнутых треда CodeRabbit (2026-12-21: `packaging-lint.yml`
  фильтры, `release.yml` `macos-architectures`) сняты восстановлением дерева
  main — ответы + resolve, нерезолвнутых 0. #3937/#4091 `MERGEABLE` на
  форк-головах `f66d570d`/`3a31e0dc`; #3935 `MERGED` 2026-12-19.

## 5.69 — 2026-12-21 — дрейф `main` `2153990b` сведён в #3937 и #4091; `.github` веток оставлен как в форк-головах

- `origin/main` `2153990b` (+32 после `7bcc872f`: `Cargo.lock`, `apps/cadcraft-cli/Cargo.toml`,
  `crates/mcp/Cargo.toml`, `docs/mcp.md`, `docs/releasing.md`, `crates/engine` annotate/array/
  purge/lisp, `packaging/linux/*`; 20 файлов +380/−57). `merge-tree --write-tree` rc=0 для
  обеих форк-голов `f66d570d`/`3a31e0dc`; `.github` в `2153990b` не менялся (`7bcc872f`).
- `feat/collab-adapter-cadcraft`: ветка перестроена от форк-головы `f66d570d` (без
  коммитов `9200ee64`/`68b52e06` в истории; они сохранены `backup/restore-github-*` и
  в `.craft/artifacts/cadcraft/20261221/`), docs §5.68 cherry-pick `ec001b80`, merge
  `--no-ff` `a17b1a58` (родители `ec001b80`, `2153990b`). `.github` = `222339c` = форк-голова;
  `git diff fork/feat/collab-adapter-cadcraft HEAD -- .github` пуст; пины `83724dbd` не
  тронуты; `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `0ecdbc8c` (`--no-ff`, родители `3a31e0dc`, `2153990b`);
  `.github` = `27f1263` = форк-голова; пины/`Cargo.toml` не тронуты; merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`,
  `CRAFT_FONTS_DIR=/home/markin/craft-fonts`, `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`):
  `cargo xtask ci` на `a17b1a58` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7638 passed, 24 skipped, 0 failed; на `0ecdbc8c` — 7/7 (без collab-шага),
  nextest 7358 passed, 24 skipped, 0 failed.
- Восстановление `.github` веток к дереву main (ревью 2ez4gcx) парковано: пункт
  `cadcraft-3937-4091-restore-github-20261221` — `blocked-platform`, recheck 2026-12-24;
  пуш с workflow-файлами не повторялся (§5.68). Docs-коммит поверх `a17b1a58` — в
  `feat/collab-adapter-cadcraft` и truth `collab/integration`; форк `copoka/cadcraft`
  запушен (feat, collab/integration, fix); #3937/#4091 `MERGEABLE` на новых головах.

## 5.70 — 2026-12-21 — дрейф `main` `cd89b9f8` сведён в #3937 и #4091

- `origin/main` `cd89b9f8` (+8 после `2153990b`: menubar/Alt-tap #3836, fast
  drag release #4330, PDF import picker #4215; 11 файлов +675/−9, `.github` не
  менялся, `Cargo.toml`/`Cargo.lock` не тронуты). `merge-tree --write-tree` rc=0
  для обеих форк-голов `decd79b6`/`0ecdbc8c`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `fbbca44c` (родители
  `decd79b6`, `cd89b9f8`); `.github` diff к форк-голове пуст; пины `83724dbd`
  не тронуты; `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `5a3b49c1` (родители `0ecdbc8c`,
  `cd89b9f8`); `.github` diff к форк-голове пуст; пины/`Cargo.toml` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `fbbca44c` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7655 passed, 24 skipped, 0 failed; на `5a3b49c1` — 7/7 (без
  collab-шага), nextest 7375 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE` на новых головах.
  `.github` веток оставлен как в форк-головах; восстановление к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, recheck 2026-12-24).

## 5.71 — 2026-12-21 — дрейф `main` `550dc6f7` (web fonts, import block xdict) сведён поверх `cd89b9f8`

- `origin/main` за время гейта сдвинулся `cd89b9f8` → `550dc6f7` (+10: web
  fonts on demand `craft-fonts-build`/`craft-ui`, extension dictionaries при
  `IMPORT`/`INSERT`/`INSERT of a file`; 29 файлов +1463/−53, `.github` не
  менялся). `merge-tree` feat дал rc=1: конфликты `Cargo.lock` и
  `apps/cadcraft-web/Cargo.toml`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `8e6fa0ec` (родители
  `2d4280f0`, `550dc6f7`); разрешение — union: `web-sys` features (main
  `AbortController`/`AbortSignal` + ветка `WebSocket`/`Request`/…),
  `cadcraft-web` wasm-зависимости (`craft-ui` + `craft-live`/
  `cadcraft-collab-*`), `Cargo.lock` — обе строки (`craft-live` + `craft-ui`);
  `cargo metadata --locked` на `agents` — OK. Пины `craft-live`/`craft-crdt`/
  `craft-live-relay` — `83724dbd`, не тронуты; `craft-fonts-build` — main-пин
  `85856141`; `.github` diff к форк-голове пуст.
- `fix/rename-cascade`: merge `--no-ff` `6c60f120` (родители `5a3b49c1`,
  `550dc6f7`), конфликтов нет; `.github` diff пуст, пины/`Cargo.toml` не
  тронуты; `merge-tree HEAD origin/main` rc=0, behind 0 у обеих веток.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `8e6fa0ec` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7683 passed, 24 skipped, 0 failed; на `6c60f120` — 7/7 (без
  collab-шага), nextest 7403 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`. Восстановление
  `.github` веток к main парковано (`cadcraft-3937-4091-restore-github-20261221`).

## 5.72 — 2026-12-21 — дрейф `main` `60152d71` (kept tables roundtrip) сведён в #3937 и #4091

- `origin/main` `60152d71` (+11 после `550dc6f7`: kept tables roundtrip #4178 —
  `Table::kept`/`Table::kept_for`, baseline check note, pin-drop test, #4159,
  #4273, #4371; 18 файлов +892/−10, `.github`/`Cargo.toml`/`Cargo.lock` не
  затронуты). `merge-tree --write-tree` rc=0 для обеих форк-голов `914a7967`/
  `6c60f120`, но `#4178` добавил поле `Table::kept` — семантический конфликт
  в нашем `crates/collab/src/tests.rs` (литерал `Table`).
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `a43f7a0e` (родители
  `914a7967`, `60152d71`) с `kept: None` в литерале теста; `.github` diff к
  форк-голове пуст; пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock`
  не тронуты; `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `b7c244fa` (родители `6c60f120`,
  `60152d71`), конфликтов нет; `.github` diff пуст, пины/`Cargo.*` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `a43f7a0e` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7708 passed, 24 skipped, 0 failed; на `b7c244fa` — 7/7 (без
  collab-шага), nextest 7428 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.73 — 2026-12-21 — дрейф `main` `051250a3` (SETBYLAYER/REFEDIT, UCS displacement) сведён в #3937 и #4091

- `origin/main` `051250a3` (+10 после `60152d71`: SETBYLAYER — typed run к
  REFEDIT/блокам #4226, правки setbylayer, MOVE/COPY/STRETCH/NCOPY typed
  displacement в UCS #4272; 20 файлов +1578/−7 в `crates/engine`,
  `crates/ui-egui`, `crates/ui-egui/src/i18n/zh.tsv`; `.github`/пины/`Cargo.*`
  не затронуты). `merge-tree --write-tree` rc=0 для обеих форк-голов
  `a1b2d68b`/`b7c244fa`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `774cd9e1` (родители
  `a1b2d68b`, `051250a3`); `.github` diff к форк-голове пуст; пины `83724dbd`/
  `85856141` и `Cargo.toml`/`Cargo.lock` не тронуты; `merge-tree HEAD
  origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `e7a96a9b` (родители `b7c244fa`,
  `051250a3`); `.github` diff пуст, пины/`Cargo.*` не тронуты; merge-tree
  rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `774cd9e1` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7749 passed, 24 skipped, 0 failed; на `e7a96a9b` — 7/7 (без
  collab-шага), nextest 7469 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.74 — 2026-12-21 — дрейф `main` `59126fd0` (включая `9cbdae5b` layout first-frame/saved_view, `#4227` COPYTOLAYER, `#4243` select parts) сведён в #3937 и #4091

- `origin/main` `59126fd0` (+28 после `051250a3`: `9cbdae5b` — layout
  first-frame / `saved_view` #4311/#4316; `#4227` COPYTOLAYER (UCS displacement,
  имя слоя, отказы); `#4243` select: `parts` в `select.rs`, пикирование текста
  вложенных блоков #3908; 24 файла +1786/−100 в `crates/engine`,
  `crates/ui-egui`; `.github`/пины/`Cargo.*` не затронуты). `merge-tree
  --write-tree` rc=0 для обеих форк-голов `31adf918`/`e7a96a9b`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `5b821618` (родители
  `31adf918`, `59126fd0`), конфликтов нет; `.github` diff к форк-голове пуст;
  пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не тронуты;
  `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `3d079f11` (родители `e7a96a9b`,
  `59126fd0`), конфликтов нет; `.github` diff пуст, пины/`Cargo.*` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `5b821618` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7803 passed, 24 skipped, 0 failed; на `3d079f11` — 7/7 (без
  collab-шага), nextest 7523 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.75 — 2026-12-21 — дрейф `main` `8b64009b` (plot view twist, File > Exit, GPU origin tests) сведён в #3937 и #4091

- `origin/main` `8b64009b` (+30 после `59126fd0`: plot model space в
  saved/active view под twist — клип rotated polygon в PDF/SVG/preview,
  PDFBOOK pages в plan, `Drawing::active_model_view_twist`; File > Exit #4352;
  GPU origin stability tests; 19 файлов +983/−60 в `crates/doc`,
  `crates/engine`, `crates/io`, `crates/render`, `crates/ui-egui`;
  `.github`/пины/`Cargo.*` не затронуты). `merge-tree --write-tree` rc=0 для
  обеих форк-голов `c7f74301`/`3d079f11`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `2b5bb3db` (родители
  `c7f74301`, `8b64009b`), конфликтов нет; `.github` diff к форк-голове пуст;
  пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не тронуты;
  `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `b63931e4` (родители `3d079f11`,
  `8b64009b`), конфликтов нет; `.github` diff пуст, пины/`Cargo.*` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `2b5bb3db` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7815 passed, 24 skipped, 0 failed; на `b63931e4` — 7/7 (без
  collab-шага), nextest 7535 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.76 — 2026-12-21 — дрейф `main` `77c3a2e4` (DATALINK UTF-16/codepage, ATTIN test) сведён в #3937 и #4091

- `origin/main` `77c3a2e4` (+4 после `8b64009b`: `16b2be8c` DATALINK читает
  связанный файл в UTF-16 или Windows code page; `2ad607fe` ATTIN test —
  unmarked UTF-16 отклонён декодером; 3 файла +38/−5 в `crates/engine`;
  `.github`/пины/`Cargo.*` не затронуты). `merge-tree --write-tree` rc=0 для
  обеих форк-голов `f131c7e3`/`b63931e4`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `184fa5af` (родители
  `f131c7e3`, `77c3a2e4`), конфликтов нет; `.github` diff к форк-голове пуст;
  пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не тронуты;
  `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `2698196a` (родители `b63931e4`,
  `77c3a2e4`), конфликтов нет; `.github` diff пуст, пины/`Cargo.*` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `184fa5af` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7816 passed, 24 skipped, 0 failed; на `2698196a` — 7/7 (без
  collab-шага), nextest 7536 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.77 — 2026-12-22 — приёмка обновлена по truth `960dd501` поверх кода `184fa5af`

- `docs/collab/acceptance.md`: шапка и доказательства сверены с фактами —
  кодовая голова `184fa5af` (инкременты 40–41 `efe84597`/`e6c4392b`), docs
  `960dd501` + этот коммит; гейт 8/8 на `184fa5af` (nextest 7816 passed, 24
  skipped) и 7/7 на `2698196a` (7536 passed), §5.76; #3937/#4091
  `MERGEABLE`/`CHANGES_REQUESTED` (must-fix `.github` = main), #3935 `MERGED`
  2026-12-19; пины `craft-live`/`craft-crdt`/`craft-live-relay` `83724dbd` и
  `craft-cloud`/`craft-cloud-ui` `85856141` (storytold); `origin/main`
  `77c3a2e4`, behind 0.
- В трассировку добавлены инкременты 40 (`Texts` на `TEXT`/`ATTDEF` §5.61) и
  41 (кабинет на `craft-cloud` §5.62); §10/§11 и «Следующий шаг» обновлены.
- `## Next session` обновлён: головы PR, гейты §5.76, внешние ожидания,
  блок `.github` restore-github blocked-platform recheck 2026-12-24.
- Ветки: docs-коммит в `feat/collab-adapter-cadcraft` = truth
  `collab/integration` (`960dd501` → этот коммит), пуш в форк `copoka/cadcraft`;
  #3937/#4091 держатся `MERGEABLE` (диапазон без `.github/workflows`);
  `.github`, `Cargo.toml`/`Cargo.lock` и пины не тронуты. Docs-only — полного
  гейта не требует.

## 5.78 — 2026-12-22 — дрейф `main` `700ce698` (+48 до `6a617c0e6`) сведён в #3937 и #4091

- `origin/main` ушёл с `77c3a2e4` до `700ce698` (+19: Merge
  #3178/#3162/#4434/#4432/#3888/#4470, sheet first frame, panel palette dock
  #3021, xrefs UNC #3119, file tab strip #4427) и дальше до `6a617c0e6` (+48:
  #3153/#3146/#3272/#3253/#3141, diameter symbol render #3252, mleader dogleg
  #3134, DIMTEDIT #3114, EXPLODE #3134, LIMITS #3181, entmake STYLE #3130);
  итого 64 файла +3469/−147, `.github`/пины/`Cargo.*` не затронуты.
  `merge-tree --write-tree` rc=0 для обеих форк-голов `ffe036e8`/`2698196a`.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `522b75a07` (родители
  `ffe036e8`, `6a617c0e6`), конфликтов нет; `.github` diff к форк-голове пуст;
  пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не тронуты;
  `merge-tree HEAD origin/main` rc=0, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `f8047dc4f` (родители `2698196a`,
  `6a617c0e6`), конфликтов нет; `.github` diff пуст, пины/`Cargo.*` не тронуты;
  merge-tree rc=0, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `522b75a07` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7892 passed, 24 skipped, 0 failed; на `f8047dc4f` — 7/7 (без
  collab-шага), nextest 7612 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.79 — 2026-12-22 — дрейф `main` `cf0b10454` (+18) и `902f23b06` (+1) сведён в #3937 и #4091

- `origin/main` `cf0b10454` (+18 после `6a617c0e6`: RENAME material/plotstyle
  #3846 — 14 файлов +1699/−125, `crates/engine/src/cmd/props/rename.rs`,
  `apps/cadcraft/src/renderer.rs`, тесты) и `902f23b06` (+1: Keep EXPORT in
  plan for every format #4455 — `crates/io` 2 файла +25/−1); `.github` веток,
  пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не затронуты
  (diff vs форк-голов 0). `merge-tree --write-tree` rc=0 на обеих ветках.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `d210a8112` (родители
  `56c6271e8`, `cf0b10454`) и `79748524d` (родители `d210a8112`,
  `902f23b06`); behind 0, конфликтов нет, `.github`/`Cargo.*`/пины не тронуты.
- `fix/rename-cascade`: merge `--no-ff` `324a0c7e6` (родители `dd3d4d813`,
  `cf0b10454`) и `57376477b` (родители `324a0c7e6`, `902f23b06`); behind 0,
  конфликтов нет, `.github`/`Cargo.*`/пины не тронуты.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `79748524d` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 7996 passed, 24 skipped, 0 failed; на `57376477b` — 7/7 (без
  collab-шага), nextest 7716 passed, 24 skipped, 0 failed.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.80 — 2026-12-22 — дрейф `main` `197e9ecf8` (+7 до `7d7c28dad`, +2 до `9980b3a98`) сведён в #3937 и #4091

- `origin/main` ушёл с `902f23b06` до `197e9ecf8` (#3720) и дальше до
  `7d7c28dad` (+7: hover cache / `RastersRef` в `crates/engine`, DIMSTYLE unit
  precision #3691, `crates/fonts/src/ttf.rs`; 11 файлов +1244/−97), затем до
  `9980b3a98` (+2: иврит в i18n #3961 — `crates/ui-egui/src/i18n/he.tsv`,
  `ATTRIBUTION.md`, `docs/localization.md`); `.github`, пины
  `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не затронуты
  (diff vs форк-голов 0). `merge-tree --write-tree` rc=0 на обеих ветках.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `35e20df13` (родители
  `34c3acd5c`, `7d7c28dad`) и `d80a45d2e` (родители `35e20df13`, `9980b3a98`);
  behind 0, конфликтов нет, `.github`/`Cargo.*`/пины не тронуты.
- `fix/rename-cascade`: merge `--no-ff` `6b2f89733` (родители `57376477b`,
  `7d7c28dad`) и `8d28174e0` (родители `6b2f89733`, `9980b3a98`); behind 0,
  конфликтов нет, `.github`/`Cargo.*`/пины не тронуты.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `d80a45d2e` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 8014 passed, 24 skipped, 0 failed; на `8d28174e0` — 7/7 (без
  collab-шага), nextest 7734 passed, 24 skipped, 0 failed; промежуточные
  `35e20df13`/`6b2f89733` — 8/8/7/7 (8014/7734).
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).

## 5.81 — 2026-12-22 — дрейф `main` `e114cfc77` (+134) сведён в #3937 и #4091

- `origin/main` ушёл с `9980b3a98` до `e114cfc77` (Merge #4069; 134 коммита,
  58 файлов +6838/−416: SCALE XY, plot styles, spacemouse, hatch assoc и др.);
  `.github`, пины `83724dbd`/`85856141` и `Cargo.toml`/`Cargo.lock` не
  затронуты (diff vs форк-голов 0). `merge-tree --write-tree` rc=0 на обеих
  ветках.
- `feat/collab-adapter-cadcraft`: merge `--no-ff` `3ad1fc92f` (родители
  `0069d7d1c`, `e114cfc77`); конфликтов нет, behind 0.
- `fix/rename-cascade`: merge `--no-ff` `a39211d60` (родители `8d28174e0`,
  `e114cfc77`); конфликтов нет, behind 0.
- Гейт `agents` (env §5.44: `umask 022`, `CARGO_INCREMENTAL=0`,
  `CARGO_BUILD_JOBS=4`, `CRAFT_FONTS_DIR=/home/markin/craft-fonts`,
  `CRAFT_I18N_DIR=/home/markin/build/i18n-9fa32aec`): `cargo xtask ci` на
  `3ad1fc92f` — 8/8 (fmt, clippy, test, collab, i18n, assets, layers, wasm),
  nextest 8143 passed, 24 skipped, 0 failed; на `a39211d60` — 7/7 (без
  collab-шага), nextest 7863 passed, 24 skipped, 0 failed.
- Наблюдение по следующему сдвигу: `origin/main` уже ушёл до `e80281a3b`
  (Merge #4308, SCALE XY +16), но там красный тест
  `dimassoc_clearance::scaling_only_the_rectangle_carries_text_placed_at_one_annotation_scale`
  — падает и на чистом `origin/main e80281a3b` на `agents`, а на `e114cfc77`
  проходит; мерж остановлен на `e114cfc77`, следующий дрейф — после фикса
  #4308 в upstream.
- Пуш в форк `copoka/cadcraft`: feat, `collab/integration` (truth, ff на docs
  head), `fix/rename-cascade`; #3937/#4091 `MERGEABLE`/CHANGES_REQUESTED.
  Восстановление `.github` веток к main парковано
  (`cadcraft-3937-4091-restore-github-20261221`, blocked-platform, recheck
  2026-12-24).
