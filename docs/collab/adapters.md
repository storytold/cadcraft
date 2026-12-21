# План адаптера CADCraft к контрактам RFC-0020

App-local протокол закрыт (ADR-0021 §3): #2934–#2938 закрыты как superseded
RFC-0020; открыт один PR из форка — #3937 (`feat/collab-adapter-cadcraft`,
ещё не влит). Ветка `collab/2938-threads` (`f1119912`) остаётся в
`copoka/cadcraft` источником для адаптера. Эта страница — её инвентарь: что
каждый модуль становится под контрактами, какие шесть поверхностей адаптер
обязан закрыть и что несут инкременты #3937. Трассировка 11 критериев
`TASK.md` — `docs/collab/acceptance.md`.

## Что держит ветка

| модуль | строк | роль под RFC-0020 |
|---|---|---|
| `crates/collab` | 4 417 | Change set (`EntityCreate/Replace/Delete/Order`, table/layout с каскадами и tombstone, block definition целиком), `apply`, `diff`/`diff_all`, `TableRegistry`, `OpContext`, `Presence`, конверт `message.rs`, wire `Op/Applied/Reject/Outcome`, парсер команд (2 503). Ядро без cmdline — около 900. |
| `crates/collab-server` | 4 872 | `Room` — авторитетная половина session-контракта: версия, дедуп `opId`, structural на актуальной `baseVersion`, per-user undo, журнал, checkpoint и снапшот DXF вне блокировки, `cabinet.rs` (commit), `auth` (HS256), `policy` (роль, deny-list, лимиты), `presence` (TTL 30 с), `net` (WebSocket). |
| `crates/collab-client` | 1 788 | Реплика: порядок версий, `Gap`, resync, outbox; `driver` — транспортно-независимый автомат; `ws` и web-wasm транспорты. |
| `crates/ui-egui/src/collab.rs` | 1 267 | Feature flag, индикатор `synced`/`pending`/`offline`/`error`, окно участников, курсоры presence, гейт viewer, `save` → commit комнаты, `undo`/`redo` — свои шаги участника (`LiveHistory`), inverse уходит как обычная правка. |
| `crates/ui-egui/tests/collab_cmdline.rs` | 1 767 | Сценарии с двумя/тремя клиентами — заготовка conformance-набора. |
| `apps/cadcraft-web` | 1 273 | Host-bridge: `cadcraft:session`, `cadcraft:commit`/`cadcraft:committed`; таб `craft_web_host` запинен на голову незалитого #716. |
| `docs/collab` | — | `adapters.md` — этот инвентарь; `acceptance.md` — трассировка 11 критериев `TASK.md`; `STATUS.md` — инкременты, замеры и гейты. |

## Шесть поверхностей

1. **Session.** Упорядоченная подача с непрозрачными scope-locks для
   некоммутирующих команд и lock-free путь текста. Сейчас порядок один:
   `Mutex<Room>`, все операции сериализуются; `OpKind` различает
   `Command`/`Primitive`/`Structural`, structural принимается только на
   актуальной `baseVersion`, повтор `opId` отвечается из окна, join идёт
   снапшотом частями по 512 KiB. Пробел — scope: цельная блокировка строже
   контракта. Адаптер выводит scope из команды и `context` и отдаёт таблицу
   блокировок общему слою, когда контракт появится.

2. **Presence.** Эфемерный latest-wins на участника: TTL 30 с, роль
   подставляется сервером из JWT до пересылки, в версию/журнал/снапшот не
   попадает. Проекция — пространство, курсор в мировых координатах, выбор,
   активный слой, вид. Панель участников рисует само приложение
   (`ui-egui/src/collab.rs`), а не `craft_ui::presence::PresenceBar` (влита в
   #160, у нас пин старше); список участников хоста — #716. Неизвестную роль
   хоста `role_from_host` не угадывает: при подключении #716 её надо свести к
   `viewer`, не к `editor`.

3. **Texts.** Есть с инкремента 20, расширено до однострочных видов в
   инкременте 40: `craft_live::Texts` на релее и в клиенте, адрес —
   `cadcraft:mtext/<HANDLE>` (содержимое `MTEXT`), `cadcraft:text/<HANDLE>`
   (значение однострочного `TEXT`), `cadcraft:attdef/<HANDLE>/<TAG>` (значение
   `ATTDEF`, тег сверяется) и `cadcraft:attrib/<HANDLE>/<TAG>` (значение
   атрибута блока). Оболочка (геометрия, стиль, размещение, handle) остаётся
   на упорядоченном пути, символы — lock-free; чужой вид или тег —
   `TextError::Unknown`, `EntityDelete` и геометрическая правка упорядоченного
   пути выигрывают (зеркало удалённый объект не возвращает). Окно live-текста
   берёт `TEXT`/`ATTDEF` и атрибуты выбранного `INSERT`; однострочные
   виды правятся однострочным полем, многострочное — только у `MTEXT`.
   Черновик (`TextDraft`) переезжает через реконнект вместе с историей в
   `Resume`, чтобы после resume продолжать счётчик `ElementId` под тем же
   `ReplicaId`. `Texts` на `craft-crdt` (инкремент 24); override размера пока
   не адресуется — его правка идёт `EntityReplace`.

4. **Модель DXF/DWG.** `Drawing` покрывает header, `foreign` (сырые объекты
   файла), слои/типы линий/стили, блоки, model space и layouts, активный layout,
   виды, VPORTS, UCS, состояния слоёв, группы, таблицы печати, constraints,
   масштабы. Change set закрывает сущности одного пространства и порядок
   отрисовки, записи Layer/Layout/Block (создание, переименование, правка
   свойств, объекты нового макета), определение блока целиком, переменные
   header (кроме вида, производных значений, `HANDSEED` и текущих настроек
   участника), активный layout; с седьмого инкремента — записи Linetype и
   TextStyle, с восьмого — DimStyle, MLeaderStyle и TableStyle: создание,
   переименование со ссылками, правка свойств и удаление; с девятого —
   графические и размерные constraints с их параметрами и таблицы печати;
   с десятого — группы, виды, VPORTS, UCS и состояния слоёв; с одиннадцатого —
   аннотативные масштабы (`SCALELISTEDIT`): добавление, правка отношения и
   удаление. Масштаб не переименовывается: такого `RENAME` в движке нет, а
   аннотативный объект хранит копию масштаба, а не ссылку на запись.
   Идентификаторы — файловые `Handle`:
   уникальны, переживают round-trip, не переиспользуются. Несмоделированное:
   DXF пишет сырые объекты обратно; запись DWG теряет неизвестные типы, DXF
   ≥R2013 — SAT-текст, и это уходит в `not_saved`. Правило адаптера: реплики
   меняют чертёж только change set'ом и никогда не перекодируют часть файла,
   которую не моделируют.

5. **Commit кабинета.** Комната пишет файл из авторитетного чертежа
   (`CommitFormat::{Dxf,Dwg}`) и шлёт `{fileId, name, bytes, sha256, version,
   expectedVersion}`; `expectedVersion` — etag прошлого коммита, `409` не
   перезаписывает, а оставляет файл для «сохранить копию»; `not_saved` идёт в
   предупреждение и аудит кабинета (ADR-0009); commit готовится вне блокировки
   комнаты, повтор той же версии отвечается из памяти. Словарь — общий
   `craft-cloud` (инкремент 41, `craft-cloud` и `craft-cloud-ui` feature `cloud`
   с пина 85856141): `Publication` несёт `craft_cloud::Entry` (`id` — `fileId`,
   `name`, `etag` — etag прошлого коммита, `size`/`kind`/`writable`), сериализация
   остаётся прежними полями job'а; `Answer` — `Result<Entry, Fault>` плюс оба
   списка ADR-0009: сохранение — `Event::Saved` с новым `Entry` (`Answer::event`),
   `409` — `Fault::Conflict` с сохранением байтов для копии, отказ —
   `Fault::Refused`; `Verdict::from_error` читает `craft_cloud::Error`;
   `SaveQueue` берёт `expectedVersion` из `Entry::etag` прошлого принятого
   коммита. `notSaved`/`unsupported` едут в job и каждом ответе. Это маппинг,
   а не второй протокол; endpoint кабинета — в репозитории (инкремент 28,
   `collab-server/src/endpoint.rs` и `tls.rs`), открыт только маппинг на
   `craft-cloud`.

6. **Роли.** JWT HS256 → `sub`; `Role::{Owner,Editor,Viewer}`; сервер
   подставляет роль в presence и отказывает viewer'у в `policy` до движка (гейт
   UI — вежливость, не гейт); deny-list файловых/UI/скриптовых команд; лимиты
   1 MiB / 5 000 объектов / 8 участников. Пробелы: `may_close` есть у роли, но
   сообщения закрытия комнаты в конверте нет; JWT с обязательным `exp`
   проверяется на handshake, отозванный токен открытый сокет не выбивает.

## Запуск

- Сервер: хост строит `LiveRelay` над `Room`, даёт ему `Journal`
  (`FileJournal` для рестарта) и обслуживает `Listener` или `TlsListener`
  (инкременты 26–31): `GET /healthz`, `GET /v1/version`,
  `POST /v1/sessions/{id}/join-token`, `GET /metrics`. Сокет — после
  WS-upgrade; TLS-терминация — файлами сертификата и ключа на старте.
- Приложение: `CADCRAFT_LIVE_URL` + `CADCRAFT_LIVE_ROOM` (+
  `CADCRAFT_LIVE_TOKEN`, `CADCRAFT_LIVE_ACTOR`, `CADCRAFT_LIVE_ROLE`), либо
  кабинетный путь `CADCRAFT_CABINET_URL` + `CADCRAFT_CABINET_TOKEN` (+
  `CADCRAFT_LIVE_SESSION`); одна переменная пары — ошибка конфигурации.
- Фича: `--features collab`; по умолчанию выключена, без переменных сессия не
  открывается и редактор остаётся одиночным.
- Лимиты: кадр 16 MiB, голова 8 KiB, соединения/участники/сущности на
  операцию — по настройкам релея (инкременты 30 и 32).

## Состояние контрактов (2026-12-13)

- `craft-libs#160` (cloud contracts) влит 2026-11-17 (`fd7232d7`):
  `Event::Saved`, `Fault::Conflict`, `Entry::etag`/`writable`, presence-контрол
  в `craft-ui`. `main` CADCraft пинит `craft-libs` на `85856141` (DXF/DWG
  bridge); live-контракты — отдельный пин ниже. С инкремента 41 маппинг
  кабинета использует `craft-cloud` и `craft-cloud-ui` (feature `cloud`) с этого
  же пина.
- Контрактные PR RFC-0020 открыты: `craft-libs#8139` (`crates/live`,
  `craft-live`) и `#345` (`craft-crdt`), `#8201` — их общий хвост. Состав:
  `Session` (ordered submit, scope locks с TTL, lock-free `crdt.*`, join от
  persistent counter, реплики от relay), `Presence`, `Invites`,
  `Conversations`, `Texts`, `MockHub`, `NoLive`. Пока PR не влиты, адаптер
  пинит их по ADR-0016 §3 из `storytold/craft-libs` на `rev = 83724dbd…`
  (голова PR #8201, `refs/pull/8201/head`; CI `git-sources` принимает только
  storytold): `craft-live`, `craft-crdt` и `craft-live-relay` — merge-коммит
  #8139 `a2dacd5e` и #8201 `410d71b4` над `bd573ed6`. Один rev обязателен:
  `craft-crdt`/`craft-live-relay` тянут `craft-live` через `path`, и два rev
  дали бы вторую копию `craft_live` и рассыпали бы типы `Session`. После
  мержа пин переезжает на merge-коммит в `storytold/main`.
- `Texts` работает на общем `craft-crdt` (инкремент 24), серверная половина
  `LiveRelay` — на общем `craft-live-relay` (инкремент 25); журнал, стор,
  endpoint/TLS, метрики и компакция остаются app-local (инкременты 26–31).
  `#128` — ядро CraftHub §2.15, не live-сессия; `#716` (web-host) открыт, его
  пин в `apps/cadcraft-web` — исключение ADR-0016 §3, в адаптер не
  переносится; `#2108` — статусы хоста, индикатор остаётся в приложении.

## Инкременты

**Первый (в открытом PR #3937).** Ветка `feat/collab-adapter-cadcraft` от
`1ed59388`, только сторона приложения, без изменения протокола:

1. `crates/collab` (L2) — `change`/`apply`/`diff`/`table`/`context`/`error`/
   `lib` с `f1119912`, сверенные с нынешним API `doc` (`entity`/`modify_entity`/
   `remove_entity`/`space_mut`/`space_of`/`bump_handseed`, `EntityStore`,
   `NamedList`/`NamedMap`). Без wire, сервера, клиента, cmdline и presence.
2. `crates/collab-commit` (L5) — `CommitPlan { version, bytes, not_saved }` и
   `may_publish`: `not_saved` считается через `engine::cmd::file::loss_on_save`
   до записи, непустой набор не публикуется молча.
3. Conformance-набор из `crates/collab/src/tests.rs`: реплики сходятся; rename
   слоя переписывает ссылки везде; блок едет определением целиком; якоря
   порядка; `foreign` не трогается; `not_saved` блокирует публикацию.

**Второй (в том же PR #3937).** Проводка стороны приложения без
транспорта и без нового протокола:
1. `crates/collab-client` (L3) — `Driver`: реплика, порядок версий, повтор
   ответа игнорируется, пробел версии возвращает `Gap { expected, got }` и
   требует снапшот, `outbox` из непрозрачных id (драйвер не знает, что за
   команда), `reject`, `resync`, состояния `Connecting`/`InSync`/`Pending`/
   `Offline`/`Error`. Приём и отдача — `(version, &[Change])`, не байты:
   сокет, очередь браузера и тест водят один автомат. Неудачный `apply`
   помечает реплику `Poisoned`, пока снапшот её не заменит.
2. `cadcraft-ui-egui` — feature `collab` (по умолчанию выключена):
   `collab::Collab` держит драйвер, `SyncStatus` отдаёт слова кабинета
   `synced`/`pending`/`offline`/`error`; без feature модуль не компилируется,
   одиночный режим не меняется. `cargo xtask ci` получил шаг `collab`:
   clippy и тест с feature, иначе workspace-гейт её не видит.
3. `apps/cadcraft` и `apps/cadcraft-web` — feature `collab`,
   форвардит `cadcraft-ui-egui/collab`. Хост-мост, сокет, presence и UI
   подключаются следующим инкрементом, когда появится контрактный PR;
   `driver` уже не зависит от их формы.

**Третий (в том же PR #3937).** Транспортный шов без wire-протокола:

1. `crates/collab-client` — `Transport`: `send(id, payload)` отдаёт запрос в
   линию, `deliver(version, changes, request)` — сторона комнаты, `take`
   забирает доставленные ответы. Кадр — id и непрозрачный payload туда,
   версия и `[Change]` обратно; ни байтов, ни сокета, ни формата кадра.
   `Loopback` — оба конца линии в одном процессе: `send` кладёт запрос,
   `requests`/`answer` играют комнату, `close`/`reopen` — обрыв и возврат.
2. `Session<T: Transport>` — `submit` ставит запрос в outbox и шлёт, `poll`
   применяет доставленные ответы (`Event`, `Resync { expected, got }`,
   `Failed`), `refuse` снимает отказ окончательно, `reconnect` меняет линию и
   повторяет непрошедшие запросы в порядке отправки, `resync` заменяет
   реплику снапшотом и повторяет outbox (комната отвечает повторный id из
   окна, ADR 0003). Пробел версии приходит вызывающему отдельно, как
   `Outcome::Resync { expected, got }`; `needs_snapshot` отвечает на другой
   вопрос — реплика отравлена несовместимым change set и без снапшота
   непригодна, даже если линия после реконнекта уже `Connecting`.
3. Тесты сессии: запрос доходит и ответ двигает реплику; закрытая линия
   держит outbox, reconnect повторяет `a1`, `a2` по порядку; пробел версии
   просит снапшот и не двигает реплику; снапшот возвращает её в строй и
   повторяет outbox, повторный ответ игнорируется; отказ не повторяется.
   Сокет и host-bridge встают как `impl Transport` без правок драйвера и
   сессии.

**Четвёртый (в том же PR #3937).** Presence и окно участников:

1. `crates/collab-client` — `Presence`: latest-wins на `(actor, window)`,
   `Role` (`editor`/`viewer`) как её ставит сервер, пространство, активный
   слой, курсор в мировых координатах. TTL 30 с без leave: ответ, который
   перестал приходить, исчезает сам; окно с тем же `actor` и другим `window`
   — отдельный участник. В версию, журнал и снапшот presence не входит.
2. `cadcraft-ui-egui` — `Collab` держит presence рядом с драйвером;
   окно `Participants` показывает слово синхронизации, имя, роль,
   пространство, слой и курсор, цвет стабилен на actor (цвет хоста
   `#rrggbb` выигрывает, незнакомый формат — палитра). Новые строки падают
   в английский до каталогов; исключение — `Participants` в `zh.tsv`: тест
   полноты китайских меню требует перевода каждой команды меню.
3. `CadApp` — поле `collab` под `cfg(feature = "collab")`, отрисовка окна в
   `draw`; `Window ▸ Participants` и `ui.toggle.presence` компилируются только
   с feature. Без feature нет ни поля, ни пункта меню, ни панели.
4. `cargo fmt --all` — гейт форка нашёл переносы, которые stable rustfmt
   склеивает (`diff.rs`, `tests.rs`, `transport.rs`, `collab-commit`); это
   отдельный коммит, кода логики он не меняет.

**Пятый (в том же PR #3937).** Транспорт поверх реальной линии и гейт viewer'а:

1. `crates/collab-client` — `Inbox` (клонируемая очередь ответов), `HostLink`
   (хост отдаёт запрос; кадр и сокет — его), `HostBridge` (link + inbox) для
   host-bridge браузера/кабинета и `Channel::pair` (очереди писателя и
   читателя сокета). Оба — `impl Transport`: драйвер и сессия не меняются,
   закрытый канал даёт `TransportError::Closed` и держит запрос в outbox.
2. `cadcraft-ui-egui` — `Collab` держит роль локального участника от хоста
   (`set_role`/`role`), `can_edit` и `allows`: viewer сохраняет zoom, pan,
   выбор, inquiry и интерфейсные команды, но `run`/`start`/`cmdline`
   отклоняют undoable-команды, undo/redo и удаляющие примитивы до движка.
   Сообщение уходит в историю; сервер по-прежнему авторитет.
3. Тесты: мост отдаёт payload нетронутым и забирает ответ из inbox; закрытый
   мост держит outbox и после reconnect повторяет `a1`, `a2` по порядку;
   каналы сокета несут запрос и ответ, упавший writer — `Closed`; viewer не
   проводит `line`/`u`/`erase.selection`, editor проводит; после `stop` права
   одиночного редактора возвращаются.

**Шестой (в том же PR #3937).** Ядро: переменные header и активный layout:

1. `crates/collab` — `Change::HeaderSet { name, value: Option<HVal> }` (снять
   переменную — это тоже изменение, иначе undo `setvar` оставит её на
   реплике) и `Change::ActiveLayout { name: Option<String> }` (None — model
   space). `diff_header` сравнивает переменные и активный layout; `diff_all`
   ставит их после таблиц и до сущностей.
2. Локальное не едет: `HANDSEED` (handle'ы раздаёт сервер), `EXTMIN`/`EXTMAX`
   (производные), вид `VIEWCTR`/`VIEWSIZE`/`VIEWTWIST`/`VIEWDIR`/`TARGET`/
   `VPOINT` (у каждого участника свой, presence) и текущие настройки
   `CLAYER`/`CECOLOR`/`CELTYPE`/`CELWEIGHT`/`CELTSCALE` (слой уже в presence).
   `apply` отказывает такому `HeaderSet` — протокольная ошибка, не тихая
   запись.
3. Тесты: установка и появление переменной едут `HeaderSet` и сходятся
   `apply`; undo удаляет переменную; локальные значения не порождают
   изменений; активный layout едет в обе стороны и берёт написание чертежа;
   `HANDSEED` и отсутствующий layout отвергаются.

**Седьмой (в том же PR #3937).** Ядро: типы линий и стили текста в change set:

1. `crates/collab` — `RecordKind::Linetype` и `RecordKind::TextStyle`; записи
   едут теми же `TableCreate`/`TableRename`/`RecordUpdate`/`TableDelete` с
   `properties`, поэтому новый wire-формат не нужен, только два новых
   значения `kind` (`linetype`, `textStyle`). `TableRegistry::reconcile` даёт
   идентификаторы и им.
2. Переименование — одна запись плюс ссылки, ровно те, что переписывает
   `RENAME` движка: у типа линии — слои, `common.linetype` сущностей в model
   space, layouts и определениях блоков и локальный `CELTYPE`; у стиля
   текста — текущий `TEXTSTYLE`, стили размеров/мультивыносок/ячеек таблиц,
   стили текста внутри сложных типов линий, тексты `Text`/`MText`/`ATTDEF`,
   атрибуты вхождений, текст мультивыносок и override `DIMTXSTY` размеров.
   Что движок не трогает (мультистрочные атрибуты, атрибуты блока у
   мультивыноски), реплика тоже не трогает: иначе она разошлась бы с
   авторитетным чертежом. Расширять каскад — правкой в `engine`, отдельным
   PR.
3. `diff` — общий `diff_records` для двух плоских таблиц (создание, rename,
   свойство, удаление) ставится перед слоями: слой, сущность или определение
   блока в том же наборе могут ссылаться на новую запись. `TableRenames`
   получил `linetypes` и `text_styles`; удаление записи каскада не имеет —
   своих объектов у неё нет.
4. Тесты (8): создание типа линии до правки слоя; переименование типа линии
   одной записью со ссылками и `CELTYPE`; переименование стиля текста с
   размерным стилем, текстом и текущим стилем; переименование в определении
   блока; правка свойств как `RecordUpdate`; удаление записи и отказ для
   встроенных `Continuous`/`Standard`; воссоздание с properties (undo);
   round-trip JSON с `kind`.

**Восьмой (2026-12-08, в том же PR #3937).** Ядро: стили размеров,
мультивыносок и таблиц в change set:

1. `crates/collab` — `RecordKind::DimStyle`/`MLeaderStyle`/`TableStyle`
   (`dimStyle`/`mleaderStyle`/`tableStyle` на проводе); записи едут теми же
   `TableCreate`/`TableRename`/`RecordUpdate`/`TableDelete` с `properties`.
   `TableRegistry::reconcile` и `TableRenames` получают три таблицы;
   `diff_records` для них идёт после стилей текста и до слоёв.
2. Переименование — одна запись плюс ссылки ровно как у движка: размерный
   стиль — `DIMSTYLE`, размеры/выноски/допуски в model space и макетах, в
   блоках — размеры и выноски (допуск в блоке движок оставляет, реплика
   тоже); мультивыноска — `CMLEADERSTYLE` и все `MLeader`; таблица —
   `CTABLESTYLE` и все `Table`, на всех трёх уровнях. Имена проверяются по
   правилам `-DIMSTYLE` и `RENAME`. Удаление каскада не имеет; `Standard` не
   удаляется и не переименовывается, проверка in-use — за `PURGE`.
3. Побочно закрыто: правки `text_style` размерных и мультивыносочных стилей,
   которые делает `style.rename`, теперь доезжают как `RecordUpdate`.
4. Тесты (9): новый стиль до сущности; rename с полным набором ссылок;
   паритет с движком в блоке; property edit; delete/undo с properties;
   round-trip JSON; переименование стиля текста доезжает до обоих стилей.

**Девятый (2026-12-08, в том же PR #3937).** Ядро: constraints и таблицы печати:

1. `crates/collab` — `RecordKind::PlotStyle` (`plotStyle` на проводе): таблица
   печати, которую чертёж держит в `plot_style_tables` и которая затеняет
   встроенную таблицу того же имени. Едет теми же
   `TableCreate`/`RecordUpdate`/`TableDelete` с `properties` (целиком
   `PlotStyleTable`), поэтому wire получает одно новое значение `kind`.
   `TableRegistry::reconcile` даёт идентификаторы и ей, `diff_records` для неё
   идёт первым в `diff_tables`: page setup макета называет таблицу, а правка
   макета идёт следом. Каскада у удаления нет — таблица ничего не держит;
   макет сохраняет имя, как после `STYLESMANAGER delete`, и печать падает на
   встроенную таблицу или свойства объекта. Переименования нет: `load` под
   новым именем создаёт новую таблицу, и `TableRename` для `plotStyle`
   отвергается, как для layout и block.
2. Constraints (`GEOMCONSTRAINT`/`DIMCONSTRAINT`) — не именованная таблица, а
   запись с собственным `id`, поэтому у неё свои варианты того же `Change`:
   `ConstraintCreate`/`ConstraintUpdate`/`ConstraintDelete` (теги
   `constraintCreate`/`constraintUpdate`/`constraintDelete`).
   `diff_constraints` сравнивает записи по `id` и тем же циклом, что
   `diff_records`: удаления отдельно от созданий и правок. Идентификатор в
   сессии не переиспользуется, но `next_id` — максимум плюс один, поэтому
   удаление и создание в одном наборе могут нести один номер: удаления идут
   первыми.
3. Порядок в `diff_all`: удаления constraints — в начале (они называют объекты
   handle'ами); создания и правки — после сущностей, вместе с параметрами.
   Солвер на реплике не запускается: сервер уже пересчитал геометрию, и она
   едет обычными `EntityReplace`/`EntityCreate`; `apply` только записывает
   запись. Ассоциативные размеры (`Dimension::assoc`) и раньше ехали внутри
   сущности размера — их определение точек следует за объектами на сервере.
4. Параметры (`PARAMETERS`, `CONSTRAINTSETTINGS`) — `Change::ParametricSet`,
   весь `Parametric` одним изменением: имена параметров входят в выражения
   constraints, поэтому параметры приходят до них. Это данные чертежа (лежат в
   файле в записи `CADCRAFT_CONSTRAINTS`), не настройки участника.
5. Тесты (5): таблица печати едет до page setup макета и сходится; правка
   свойств — один `RecordUpdate`, удаление — один `TableDelete`, rename
   отвергается; новый constraint идёт после созданных объектов, а undo
   удаляет constraints до сущностей; правка выражения — `ConstraintUpdate`,
   а параметр — `ParametricSet` перед ним; отсутствующий/чужой id —
   протокольная ошибка; round-trip JSON новых тегов.

**Десятый (2026-12-08, в том же PR #3937).** Ядро: группы, виды, VPORTS, UCS
и состояния слоёв тем же `diff_records`:

1. `crates/collab` — пять новых `RecordKind`: `View`/`Vport`/`Ucs`/
   `LayerState`/`Group` (`view`/`vport`/`ucs`/`layerState`/`group` на
   проводе). `NamedView`, `VportConfig`, `Ucs`, `LayerState` и `Group`
   становятся `NamedRecord`; `TableRegistry::reconcile` и `TableRenames`
   знают пять таблиц. Wire не меняется, кроме значений `kind`.
2. Переименования — по одной записи, ровно как у движка: `RENAME view`,
   `RENAME ucs`, `RENAME vport` (только сохранённая конфигурация, не
   `*Active`), `LAYERSTATE rename` (отказывает имени любой записи, включая
   собственный регистр) и `GROUPEDIT rename`; каскада ссылок нет — движок его
   не делает, а вид, называющий состояние слоя, после delete показывает
   «снимок отсутствует».
3. Удаления каскада не имеют. `delete_view` не трогает состояния слоёв:
   снимок `*VIEW <view>` — отдельная запись и приходит своим `TableDelete`.
   `delete_ucs` очищает только сессионные истории `UCS Previous` (их нет в
   change set); текущие `UCSNAME` и кадр макета едут `HeaderSet` и
   `RecordUpdate`, как после `UCS delete`. Группа `*A1` — такая же запись,
   как именованная: воссоздание принимает ведущий `*`, переименование — нет.
4. Порядок: UCS и VPORTS, затем состояния слоёв, вид (состояние может быть
   названо видом) и группы; всё это — до слоёв, макетов и сущностей.
   Члены группы — handle'ы, применяются как данные: сущности того же набора
   приходят следом, валидации ссылки нет.
5. Тесты (7): группа с членами, rename одной записью и удаление;
   состояние слоя до своего вида; rename вида и отказ имени; сохранённые
   VPORTS, правка и отказ `*Active`; UCS с текущими кадрами и историей,
   undo; отказ `LAYERSTATE` на собственный регистр; JSON-round-trip пяти
   `kind`. Всего в `crates/collab` 65 тестов (58 + 7).

**Одиннадцатый (2026-12-08, в том же PR #3937).** Ядро: аннотативные масштабы
(`SCALELISTEDIT`) тем же `diff_records`:

1. `crates/collab` — новый `RecordKind::Scale` (`scale` на проводе);
   `AnnoScale` становится `NamedRecord`, `TableRegistry::reconcile` знает
   список чертежа. Wire не меняется, кроме значения `kind`.
2. Переименования нет: в движке нет `RENAME` для масштаба, а `SCALELISTEDIT`
   добавляет новую запись и удаляет старую. Поэтому `TableRename` с `kind:
   scale` — протокольная ошибка, а смена имени в чертеже едет как
   `TableCreate` нового имени и `TableDelete` старого; аннотативный объект
   хранит копию масштаба (`Common::anno_scales`), так что его ссылка едет
   `EntityReplace`.
3. Добавление повторяет `SCALELISTEDIT add`: имя из 1–255 символов, свободное
   без учёта регистра, положительные конечные единицы, предел `MAX_SCALES`;
   `fill_scale` отказывает отношению, которое движок не мог бы создать.
   Правка отношения — `RecordUpdate` (reset списка заменяет вектор целиком,
   так что одноимённый масштаб с другим отношением — именно правка).
4. Удаление без каскада: `SCALELISTEDIT delete` отказывает текущему масштабу
   и используемым аннотативными объектами, поэтому авторитетный чертёж удаляет
   только свободный. Реплика не отказывает: она снимает запись, а если её
   локальный `CANNOSCALE` ещё называет её (header того же набора приходит
   раньше удалений) — падает на 1:1, а не оставляет имя без записи.
5. Порядок: масштабы — первыми в `diff_tables` (reset списка приносит записи
   обратно), `HeaderSet` с текущим масштабом идёт после них, удаления — в
   конце набора, после замен сущностей.
6. Тесты (5): новый масштаб до `CANNOSCALE`; reset создаёт и удаляет записи,
   удаление последним; смена имени как delete+create с `EntityReplace` копии и
   отказ `TableRename`; удаление текущего масштаба падает на 1:1, отсутствующая
   запись — протокольная ошибка; дубль имени, пустое имя и нулевые единицы
   отвергаются, а свободное имя с отношением 1:2.5 добавляется. Плюс
   JSON-round-trip шестого `kind`. Всего в `crates/collab` 70 тестов (65 + 5).

**Двенадцатый (2026-12-08, в том же PR #3937).** Линия по ту сторону
`Transport`: wire-формат и сокет, без правок драйвера, сессии и presence:

1. `crates/collab-client` — `transport/wire.rs`: один JSON-конверт на кадр.
   `ClientMsg::Auth` (прозрачный `Token`, `client_id`, `app`, `doc`,
   `last_version`), `Request { id, payload }` (payload команды не трогается),
   `Ping`, `Leave`; `ServerMsg::Welcome` (actor, session_id, роль от сервера,
   версия, expires_at), `Answer { version, changes: [Change], request }`,
   `Pong`, `Error`, `Close { reason, retryable }`. Имена конверта — как у
   suite-сервера (`auth`/`welcome`/`ping`/`error`/`close`), данные — те же,
   что у шва: id и payload туда, версия и change set обратно. `Token` не
   попадает ни в `Debug`, ни в ошибку; `Authenticator` остаётся у хоста.
   Роль пересекает провод словами контракта (`editor`/`viewer`) — это derive
   на `presence::Role`, поведение presence не меняется.
2. `transport/link.rs` — `Link::{send,poll,close}` и `LinkEvent`
   (`Open`/`Bytes`/`Closed`). `transport/ws.rs` — нативный клиент RFC 6455 на
   `std::net`: маскирует записи, отвечает `ping`, закрывается на `close`,
   handshake проверяет `Sec-WebSocket-Accept`; SHA-1 и base64 свои, список
   зависимостей не меняется. `transport/socket.rs` — `Socket` как
   `impl Transport`: поток шлёт `Auth` первым кадром, затем запросы сессии в
   порядке отправки, ответы кладёт в тот же `Inbox`, а `Welcome`/`Error`/
   `Closed` — в `Events` для строки состояния и роли. Сама линия ничего не
   повторяет: outbox сессии решает, что и когда переслать; закрытый сокет даёт
   `TransportError::Closed`. На wasm сокет не диалает: браузерный хост строит
   `Socket::over` над своим `Link`, как и раньше через `HostBridge`.
3. Тесты (8, `tests/it/transport.rs` + unit-тесты `ws.rs`): auth первым
   кадром и payload нетронутым; `Welcome` с ролью и версией; запрос и ответ
   двигают реплику сессии через сокет; закрытая линия держит outbox, новый
   сокет повторяет `a1`, `a2` по порядку; `Error` комнаты — событие и не
   трогает outbox; нечитаемый кадр закрывает сокет; `Close` доносит
   `retryable`; JSON-round-trip change set и редукция токена. Плюс реальный
   TCP-тест handshake: 101 и accept-ключ, маскированный кадр клиента,
   ответный кадр доходит до `LinkEvent::Bytes`; SHA-1 на известных векторах.
4. Инкремент не меняет `driver`, `session`, `presence` и `.github`.

**Тринадцатый (2026-12-11, в том же PR #3937).** Авторитетная половина
сессии: `Room` и `net` за тем же `Transport`:

1. `crates/collab-server` (L4, `cadcraft-collab-server`) — `Room`:
   авторитетный `Drawing`, один монотонный `version`, `RetryWindow`
   (`DEFAULT_RETRY_WINDOW = 10 000`, ADR 0003). Повтор `(actor, id)` отвечается
   сохранённым change set и команда не бежит снова; ответ, вытесненный из
   окна, считается новым запросом. `Peer` — actor/window/роль, разрешённые
   хостом; viewer отказывается до исполнителя. `Executor` запускает payload и
   возвращает `[Change]` (в проде — движок, в тестах — парсер); ошибка
   исполнителя не двигает ни версию, ни чертёж. `Snapshot { version, drawing }`
   и `Room::{join, snapshot, from_snapshot}` дают догон; `announce`/`visible`/
   `expire` — latest-wins на окно, actor, window и роль подставляет комната.
2. `net.rs` — `Net` и `Endpoint`: endpoint — `impl Transport`. `send` идёт в
   комнату; автор получает ответ с `request: Some(id)`, остальные — broadcast
   без id; повтор из окна — только автору. Presence-канал — отдельная очередь:
   `announce` фан-аутит штампованный ответ другим окнам, `leave` шлёт `Left`;
   `presence()` и `refused()` дренируют очереди. Ушедший endpoint —
   `TransportError::Closed`, запрос остаётся в outbox. `Session<Endpoint>` не
   менялся: `snapshot()` + `Session::resync` закрывают `Outcome::Resync`.
3. Wire, сокет, TLS и JWT не входят: хост строит `Peer` из `Authenticator` и
   говорит своим `Socket`; этот слой — то, что стоит за конвертом.
4. Тесты: 13 интеграционных и 2 unit-теста окна. Один запрос — одна версия,
   повтор из окна не исполняется; viewer не доходит до исполнителя; отказ
   команды не двигает версию; вытесненный id исполняется снова; снапшот несёт
   версию и чертёж, `from_snapshot` стартует с пустым окном; неизвестный peer
   не пишет и не публикует presence; роль/actor/window штампует хост; TTL и
   leave; две сессии сходятся через одну комнату; reconnect повторяет
   непрочитанный ответ без второй версии; gap лечится снапшотом; presence
   фан-аут и `Left`; ушедшая линия — `Closed` с outbox. `.github` не менялся.

**Четырнадцатый (2026-12-11, в том же PR #3937).** Журнал комнаты,
checkpoint вне блокировки и save job кабинета:

1. `crates/collab-server/src/journal.rs` — `Entry { version, changes }` (serde)
   и `Journal` (`DEFAULT_JOURNAL = 10 000`): `record` принимает только
   следующую версию, поэтому повтор из окна, отказ и старый id ничего не
   добавляют; `since(version)` отдаёт change set'ы для догона, `entries_since`
   — те же записи для стора хоста; вытесненный хвост и запрос впереди головы —
   `ReplayError::Gap { expected, got }`, как пробел версии в драйвере.
2. `Room` пишет журнал под тем же замком, под которым двигает версию, так что
   коммит и запись не расходятся: `Room::{journal, since, entries_since}`.
   `Room::restore(snapshot, &[Entry], executor)` поднимает чертёж и версию из
   checkpoint и хвоста, применяя сохранённые change set'ы (`apply`), а не
   команды: рестарт не исполняет их второй раз; пропуск версии — `Gap`,
   неприменимый change set — `Apply { version, reason }`.
3. `Net::{journal, since, entries_since}` и `Net::checkpoint(write)`: снапшот
   клонируется под замком и отдаётся writer'у после снятия, поэтому DXF-запись,
   стор или кабинет комнату не держат (тест: writer зовёт `net.version()`
   изнутри и не встаёт).
4. `crates/collab-commit` — `plan_checkpoint(drawing, version, format)` пишет
   файл из снапшота без пользовательского `Session` и считает потери тем же
   `loss_on_save`; `cabinet` — `Publication { fileId, name, bytes, sha256,
   version, expectedVersion }` (digest считается здесь, `sha2`) и
   `Answer::{Saved { etag }, Conflict, Refused}` с `published`/`keeps_copy`/
   `etag`: stale etag не перезаписывает, а оставляет байты для «сохранить
   копию» (TASK.md §6, ADR-0009). Endpoint кабинета остаётся у хоста.
5. Тесты: +4 в `collab-server` (журнал раз на версию, догон реплики, restore
   checkpoint+хвост и gap, checkpoint вне замка) и +3 unit журнала, +4 в
   `collab-commit` (digest-вектор, публикация, конфликт, DXF-checkpoint
   реоткрывается). `Cargo.lock` — `sha2` и версии коллаб-крейтов 0.22.0 после
   merge `main`. `.github` не менялся.

**Пятнадцатый (2026-12-12, в том же PR #3937).** Общий контракт RFC-0020
поверх ядра адаптера — `craft-live` (пин см. «Состояние контрактов»):

1. `crates/collab-server/src/live.rs` — `LiveRelay`: `impl craft_live::Session`
   и `impl craft_live::Presence` над одной `Room`. Сессия — участник комнаты:
   id от relay, актор — он же, роль сужается до двух кабинетных
   (`adapter_role`: `comment` не меняет чертёж, значит `viewer`).
   `Body::Command` — один запрос исполнителю комнаты; ответ — версия комнаты
   как `Sequence`. Scope-locks живут в адаптере (у комнаты их нет): TTL,
   `refresh`, `Locked { scope, holder }`, `LockRequired`, отказ viewer'а до
   команды; часы релея логические, хост двигает их `advance_ms` на том же
   такте, что presence. `join` нового пира отдаёт хвост журнала, `Join::After`
   и `Join::Session` — догон от версии/последнего ack, `SequenceAhead` и промах
   журнала — ошибки; выданный хвост становится состоянием пира, поэтому
   повторный resume ничего не повторяет; замки возвращаются на resume с
   остатком TTL.
2. Хвост — по одному `Body::Frame` на версию с change set'ом в JSON; клиент
   применяет их к реплике, `changes_in_tail`/`changes_of` декодируют. Presence
   — непрозрачные байты приложения, latest-wins на (сессия, kind), в версию и
   журнал не попадает; leave сессии и leave presence — разные.
3. Отказы честные: `Body::Crdt` (lock-free текста нет, `#345`) и клиентский
   `Body::Frame` — `SessionError::Invalid`; неизвестная/ушедшая сессия —
   `UnknownSession`, чужой документ — `Invalid`/`Absent`. Wire, сокет, TLS,
   JWT и кабинет не входят: это слой за конвертом хоста.
4. Тесты: +5 интеграционных (`tests/it/live.rs`: подача через контракт и
   сходимость пира по хвосту, замок и viewer-отказ, истечение и resume,
   presence latest-wins/leave, неизвестная сессия и отказы) и +1 unit
   маппинга ролей. `.github` не менялся.

**Шестнадцатый (2026-12-12, в том же PR #3937).** Клиентская половина
контракта — конверт на проводе и реплика:

1. `crates/collab-client/src/live.rs` — `LiveClient`: `impl craft_live::Session`
   над `Driver` и сессией релея. Вызовы идут конвертом `LiveCall` → `LiveAnswer`
   через `LiveLink` (хост кладёт те же значения на свой провод: `encode`/
   `decode`, JSON, непрозрачные payload'ы); `LiveBody` несёт
   `Command`/`Crdt`/`Frame` без изменений, `LiveError` повторяет
   `SessionError`, роль/пир/лок/запись хвоста — словами контракта.
2. `join` нового клиента привязан к версии реплики (`Join::After`), `resume` —
   к сессии; хвост `Body::Frame` применяется `Driver`'ом по версии.
   `submit` отдаёт `Sequence`, затем клиент догоняет реплику resume-хвостом
   (`Join::Session`): свой change set приходит так же, как чужие. Пропуск в
   хвосте, тело не change set или реплика позади sequence — `needs_snapshot`;
   `resync(drawing, version)` и повторный `join` чинят. Реконнект
   (`LiveClient::resume`) сохраняет session/replica/локи.
3. `LiveRelay::submit` больше не двигает `ack`: последовательность
   подтверждается выдачей хвоста на resume, иначе клиент не получил бы
   собственный change set. `changes_of`/`changes_in_tail`/`FrameError`
   переехали в `collab-client` (сервер реэкспортирует); тест resume в
   `collab-server` ждёт три версии.
4. Тесты: +5 в `crates/collab-client/tests/it/live.rs` — два клиента над
   `MockHub` (shim исполняет команду в change set и помнит ack сессии),
   сходимость, отказы viewer/`Crdt`/`Frame`, gap → snapshot, resume с локами,
   JSON-round-trip конверта. `.github` не менялся.

**Семнадцатый (2026-12-12, в том же PR #3937).** Приложение гоняет live-сессию
через `LiveClient` — приложение открывает комнату, тик идёт в `guarded_logic`:

1. `crates/collab-client/src/room.rs` — `LiveRoom`: `open`/`resume` по
   контракту, тик догоняет хвост, публикует presence и подаёт diff
   (`diff_all`) одним `Body::Command` под замком `drawing`; `resync` из
   снапшота; `leave` снимает presence и сессию. Чужой хвост применяется без
   подачи в том же тике. Table/layout/header и объект на отсутствующем слое
   откладываются (`Waiting`), а не угадываются: rename из одной реплики
   выглядел бы delete+create и каскадом снёс объекты слоя.
2. Presence — вторая половина контракта у клиента: `LiveCall::{Publish,
   Presence,LeavePresence}` / `LiveAnswer::Presence`, `LivePresence`,
   `impl craft_live::Presence for LiveClient`. `link_error()` отличает мёртвый
   линк от отказа релея, чтобы приложение резюмировало, а не показывало отказ.
3. Провод инкремента 12 получил кадры `ClientMsg::Live { id, call }` /
   `ServerMsg::Live { id, answer }`; `Socket::live_link()` — `LiveSocket`,
   `impl LiveLink`, auth первым кадром, синхронная пара «вызов/ответ». Хост
   кладёт `LiveCall`/`LiveAnswer` на свой провод так же, как раньше.
4. `apps/cadcraft/src/live.rs` + `App::pump_live`: `CADCRAFT_LIVE_ROOM/URL/
   TOKEN/ACTOR/ROLE`, дозвон не чаще раза в 2 с, resume по `link_down`; тик —
   в `CadApp::logic`. `DocState::adopt_live` подменяет чертёж и гасит имена и
   undo/redo старой копии; `Collab` — `start_live/pump/publish_place/
   resume_live/resync_live`, слова и участники из presence-снапшота.
5. Ограничение шага: join с историей заменяет чертёж окна; таблицы/слои/
   стили поедут, когда движок отдаст registry. Тесты: `collab-client` 48,
   `ui-egui` +3, `engine` +1; 1457 строк. `.github` и пин `bd573ed6` не
   менялись.

**Восемнадцатый (2026-12-12, в том же PR #3937).** Движок отдаёт registry
таблиц, а join с историей сохраняет правки окна:

1. `crates/engine/src/records.rs` — `Registry` идентичностей
   слоёв/макетов/стилей/видов/UCS/слоёв-состояний/групп: rename пары по тому,
   что не следует за именем (объекты слоя, объекты макета), цепочка
   сворачивается в `a → c`, повторное имя гасит пару, `adopt` следует за
   подменой чертежа молча. `DocState::take_record_renames` отдаёт пары
   приложению; `TableRenames` переехал в `cadcraft-doc`, чтобы движок и change
   set говорили одним типом.
2. `LiveRoom::tick(engine, renames)` несёт таблицы, shared header и active
   layout вместо `Waiting::Tables`/`Layers`; rename из registry — один
   `TableRename`, а не delete+create с каскадом. Незакрытые пары копятся до
   первого успешного submit; чужой хвост сбрасывает их.
3. `LiveRoom::open` берёт `Window { base, local, renames }`: файл, дельту окна
   и rename'ы. Join применяет историю к файлу, `cadcraft_collab::merge_local`
   кладёт дельту сверху по идентичности (взятый историей handle получает
   свежий, якоря/constraints/группы следуют; совпавший record становится
   `RecordUpdate`), merged чертёж отдаётся окну, реплика остаётся историей —
   первый тик публикует локальную дельту.
4. Тесты: `collab` +3 merge, `engine` +7 registry, `collab-client` +3 MockHub
   (слой с объектами; rename слоя без каскада; join с локальными правками),
   `ui-egui` call sites. Гейт `agents`: `cargo xtask ci` — 8/8; `.github` и пин
   `bd573ed6` не менялись.

**Девятнадцатый (2026-12-12, в том же PR #3937).** Каскады удаления по
идентичности и join по истории:

1. `crates/collab/src/table.rs` — `prune_references` по handle: группы теряют
   удалённых членов и исчезают пустыми, constraints/`bar_exceptions`/
   `dim_exceptions` теряют ссылки, assoc-размеры, `HatchLoop.sources` и
   `Viewport.clip` перестают указывать на удалённый объект. Слой и лист зовут
   его из собственного каскада, так что реплика без отдельных prune-изменений
   сходится с авторитетным чертежом.
2. `crates/collab/src/merge.rs` — join берёт хвост истории (`changes_in_tail`)
   как карту идентичности таблиц: объект на переименованном слое едет за
   записью, на удалённом — уходит вместе с ней; якорь порядка на удалённый
   handle переставляется в порядок окна; constraint на удалённую ссылку и
   группа с удалёнными членами не пишутся; delete/rename/update, чья запись
   переименована peer'ом, бьют по её новому имени.
3. `TableRegistry::follow`/`prune` + поле `registry` в `LiveRoom`: id — на
   сессию (из хвоста и собственного submit'а), tombstone на ушедшее имя;
   per-tick `TableRegistry::new()` убран, идентификатор больше не позиция.
4. `crates/engine/src/records.rs` — mark стиля — его referrer'ы (handle
   объектов, имя слоя), группы — члены; точное совпадение mark по таблице
   приоритетнее слота, слот — только подмножество/равенство. Rename
   переставленной строки и delete+create в одном слоте больше не путаются.
5. Тесты: `collab` +4, `merge` +6, `engine` +3; гейт `agents` на `8fbf3ce5` —
   8/8; `.github` и пин `bd573ed6` не менялись.

**Двадцатый (2026-12-12, в том же PR #3937).** Поверхность `Texts`: текст
mtext и атрибутов как адрес:

1. `crates/collab-server/src/live.rs` — `LiveRelay` реализует пинованный
   `craft_live::Texts`: один `RgaEngine` и карта `TextId`→`TextState` на
   комнату; `create`/`apply`/`state`/`text`, чужой документ и незаведённый
   текст — `Unknown`, версия не двигается, замок не берётся. `Body::Crdt`
   по-прежнему отклонён: текст — своя поверхность контракта, не тело
   последовательности.
2. Адрес — `cadcraft:mtext/<HANDLE>` (сырое содержимое `MTEXT`, инлайн-коды
   включительно) и `cadcraft:attrib/<HANDLE>/<TAG>` (значение атрибута
   блока); `TextAddress::parse` возвращает адрес, реестр не ездит.
3. `crates/collab-client/src/text.rs` — `TextStore` (клиентский конец
   `Texts`), `TextDraft` (свой прогон; `clear` метит только свои символы),
   `read_text`/`write_text` (зеркало в `Drawing` без версии).
   `LiveCall::{CreateText, ApplyText, ReadText}` / `LiveAnswer::Text`,
   `LiveTextOp`; `impl craft_live::Texts for LiveClient`;
   `LiveRoom::{read_text, adopt_text, append_text, replace_text}` — viewer
   отказан до провода; `LiveRelay::text_writer` — editor-проверка, которую
   транспорт зовёт перед поверхностью, как для команды. Кадры провода не
   менялись: вызовы внутри непрозрачного конверта инкремента 17.
4. Тесты: `collab-client` +4 unit (адреса, порядконезависимый merge, clear
   своего прогона, запись mtext/attrib), +1 конверта, +1 комнаты;
   `collab-server` +2. Гейт `agents`: `cargo xtask ci` — 8/8; `.github` и пин
   `bd573ed6` не менялись.

**Двадцать первый (2026-12-12, в том же PR #3937).** UI-редактор текста:

1. `crates/ui-egui/src/collab_text.rs` — окно `Window ▸ Shared Text`
   (`ui.toggle.text`, feature `collab`): адреса из выделения — `MTEXT` и
   атрибуты выбранного `INSERT`; combo сохраняет уже открытый адрес, поле
   многострочное для mtext и однострочное для атрибута. `Apply` пишет свой
   прогон через `LiveRoom::replace_text`, `Refresh` тянет разрешённую строку
   через `adopt_text`; источник и версия чертежа показаны.
2. `Collab::{live_text,live_adopt_text,live_replace_text}` и
   `CadApp::{live_text_read,live_text_replace,live_text_adopt}`: чтение —
   ответ релея, запись — свой прогон, зеркало чертежа возвращается в окно.
   Viewer читает и не пишет (UI + `LiveRoom` + релей); текст не двигает
   версию и не берёт `drawing`-замок.
3. Тесты: `collab-client` — обе комнаты читают одну строку, adopt совпадает;
   `ui-egui` +5 unit — адреса, паритет релея и чертежа, сходимость двух окон
   (`Ann`+`Bob`), viewer, версия 0. Гейт `agents` на `232cf5f1` — 8/8;
   `.github` и пин `bd573ed6` не менялись.

**Двадцать второй (2026-12-12, в том же PR #3937).** Большой чертёж: join
снапшотом по 512 KiB и apply 10k+:

1. `crates/collab-client/src/snapshot.rs` — `SNAPSHOT_CHUNK_BYTES` 512 KiB,
   `split_snapshot`, `SnapshotChunk { version, index, count, bytes }` (serde)
   и `SnapshotAssembly`/`assemble`: строгий порядок, одна версия и один
   count, лимит на чанк; дубль, разрыв, чужая версия и чанк после конца —
   отказ. Пустой снапшот — один пустой чанк.
2. `collab-server`: `Snapshot::chunks(write)` режет сериализованный
   клонированный снапшот на 512 KiB после снятия замка комнаты; формат байтов
   остаётся у хоста (`cadcraft-io` зовёт тест, не crate).
3. Conformance `crates/collab-server/tests/it/big.rs` (12 000 + 12 000 линий):
   DXF 1 682 421 B → 4 чанка (max 524 288), сборка байт-в-байт, декод 12k;
   join 0.4 мс, peer join 0.1 мс; change set 12 000 изменений (5 196 001 B):
   submit+apply 304 мс, догон пира 109 мс, прямой `apply` 24 мс; оба клиента
   сходятся, `InSync`; DXF реплики 3 374 543 B. Гейт `agents`: `cargo xtask ci`
   — 8/8; `.github` и пин `bd573ed6` не менялись.

**Двадцать третий (2026-12-12, в том же PR #3937).** Остаток TASK §8 —
commit-байты комнаты открывает стороннее приложение:

1. `crates/collab-commit/tests/it/main.rs` — env-gated (`CRAFT_SOFFICE=1`)
   конформанс: комната с двумя клиентами и слоями (`WALLS`, `DOORS`), DXF-план
   пишется в файл; LibreOffice Draw импортирует его в PDF и PNG; PNG
   декодируется `image`, проверяются две полосы разной ширины — по одной на
   слой. Без переменной тест возвращается до записи, `cargo xtask ci` без
   LibreOffice не ломается. Пустой чертёж контролем не годен: LibreOffice не
   грузит DXF без сущностей.
2. Замер `agents` (LibreOffice 24.2.7.2): 17 206 B DXF → 1 833 B PDF,
   5 832 B PNG, 2.5 с; `cargo xtask ci` — 8/8 на голове `2b90a052`.
3. Остаток §8: на `agents` нет LibreCAD/QCAD/ezdxf — проверка и команда замера
   в STATUS §5.29; внешнего ридера DWG на хосте нет (DWG идёт через мост).

**Двадцать четвёртый (2026-12-12, в том же PR #3937).** `Texts` на общем
`craft-crdt`:

1. `crates/collab-client/src/text.rs`: `TextStore` — привязка к документу над
   `craft_crdt::CrdtTexts` вместо локального `craft_live::RgaEngine`; адреса
   `cadcraft:mtext/<HANDLE>` и `cadcraft:attrib/<HANDLE>/<TAG>` не менялись,
   чужой документ — `Unknown` до движка, повтор op-id — no-op, удаление —
   tombstone, `TextState` непрозрачен. `ensure` теперь отдаёт `Result`.
2. Пин `craft-live` сдвинут с `bd573ed6` на `269f4327` — прямой child, чьё
   `crates/live` байт-в-байт равно `bd573ed6`; иначе `craft_crdt` реализует
   `Texts` из другой копии контракта. `craft-crdt` — workspace-зависимость с
   тем же rev.
3. Тесты: вставка внутри удалённого прогона выживает; два стора сходятся в
   любом порядке; replay не дублирует; чужой документ — `Unknown`; зеркало
   двигает версию 0. Гейт `agents` — 8/8; `.github` не менялся.

**Двадцать пятый (2026-12-12, в том же PR #3937).** Серверная половина `LiveRelay` на
общем `craft-live-relay`:

1. `crates/collab-server/src/live.rs`: `LiveRelay` держит `craft_live_relay::Relay` с
   пина `269f4327` — сессии, реплики, scope-locks с TTL, логические часы и presence
   общие. Комната остаётся исполнителем и владельцем change set'ов.
2. `submit` идёт через общий `craft_live::Session`: роль и замок проверяет он, sequence
   резервируется там же; `RoomJournal` (`Journal`) исполняет команду в комнате до
   подтверждения и хранит на этом sequence `Body::Frame` с change set'ом. Отказ
   исполнителя не двигает sequence. `Body::Crdt` и клиентский `Body::Frame` отклонены
   до общего релея; `comment` сужен до viewer'а комнатой.
3. Хвост join/resume — журнал комнаты (фреймы change set) после последней выданной
   версии; `Sequence` контракта — версия комнаты, счётчик общего релея внутренний.
   Presence latest-wins, `advance_ms`, id и реплики — общие; wire-конверт и
   replay-дедуп не менялись.
4. Тесты: `collab-server` 26 интеграционных (двухклиентский join, reconnect/resume с
   локами, presence, большой чертёж) + unit и doctest; `Cargo.lock` — только
   `craft-live-relay`. Гейт `agents` — 8/8; `.github` и пин не менялись.

**Двадцать шестой (2026-12-13, в том же PR #3937).** Журнал общего релея у хоста:

1. `crates/collab-server/src/live.rs`: адаптер не держит своей копии журнала —
   `RoomJournal` пишет change set, закоммиченный на зарезервированном sequence, в
   стор хоста (`Arc<dyn Journal>`); `LiveRelay::with_journal` переигрывает стор до
   приёма команд, `journal()` отдаёт тот же `Arc`, `sequence()` — durable-счётчик.
2. `LiveRelay::restore(document, checkpoint, executor, journal)` восстанавливает
   комнату из снапшота и фреймов после него: применяются change set'ы, а не команды.
   Отказы — `RestoreError::{Store,Entry,Version,Replay}` без паники; окно повторов
   после рестарта пустое.
3. Отказ стора отказывает команду и не двигает sequence; комната уже выполнила
   команду, поэтому хост перезапускает её из чекпоинта и стора (документировано).
4. Тесты `collab-server/tests/it/journal.rs`: change set в сторе совпадает с хвостом
   пира; рестарт возвращает счётчик, чертёж и историю и продолжает нумерацию; полный
   диск не двигает sequence; стор впереди комнаты — `Version` и чекпоинт джойнит его.
   Гейт `agents` — 8/8; `.github`, пин и `Cargo.lock` не менялись.

**Двадцать седьмой (2026-12-13, в том же PR #3937).** Постоянный стор журнала:

1. `crates/collab-server/src/store.rs`: `FileJournal` — append-only файл записей
   `[u32 LE длина][байты]` после заголовка `CADCJRN1`; `open` валидирует весь
   префикс, `append` пишет запись и делает `fsync` до ответа, `read_all` читает
   файл заново и сверяет его с провалидированным префиксом. Это и есть
   `Arc<dyn craft_live_relay::Journal>` для `LiveRelay::{with_journal,restore}`;
   своей копии журнала у адаптера нет.
2. Рваный хвост и битый файл — отказ без паники: `StoreError::{Header,TornTail,
   Record,Changed,Broken,Io}`. Запись, оборванная на длине или теле, ловится на
   `open`; файл, изменившийся после `open`, — на чтении/добавлении. В обоих
   случаях sequence не двигается, потому что стор не ответил.
3. Контракт `fsync`: `append` возвращает `Ok` только после `sync_all`; неудачный
   append откатывает файл к провалидированной длине, а если откат не удался, стор
   помечается `Broken` и больше ничего не обещает. Первое открытие пустого файла
   пишет заголовок и синхронизирует каталог.
4. Тесты `collab-server/tests/it/store.rs`: пустой/битый файл, reopen и
   продолжение, рваный хвост на `open` и после него (sequence стоит), рестарт
   релея из файла с продолжением нумерации и тем же чертежом. Пакет — 36
   интеграционных + doctest; `clippy --all-targets -- -D warnings` чист; гейт
   `agents` — 8/8. `.github`, пин `269f4327` и `Cargo.lock` не менялись.

**Двадцать восьмой (2026-12-13, в том же PR #3937).** Endpoint кабинета и TLS:

1. `crates/collab-server/src/endpoint.rs`: `GET /healthz` (статус, sequence, версия,
   число окон), `GET /v1/version` (сервер и контракт `"1"`),
   `POST /v1/sessions/{id}/join-token` за сервисным Bearer-токеном кабинета.
   Разбор головы с лимитом 8 KiB, `400`/`404`/`431` — в адаптере; health и
   выдача токена — трейт `Cabinet` хоста (ACL и секрет остаются у него).
2. `crates/collab-server/src/tls.rs`: `TlsListener`/`server_config` на rustls с
   провайдером `ring`; сертификат (цепочка PEM) и ключ (PKCS#8/PKCS#1/SEC1)
   читаются из файлов на старте, битая пара отказывает до `bind`. После ответа
   уходит `close_notify`. Plain `Listener` — для хоста с TLS перед процессом;
   TLS-модуль нативный (`cfg(not(wasm32))`), wasm-гейт L4 не меняется.
3. Тесты `collab-server/tests/it/cabinet.rs`: health/version, три исхода
   join-token, `404`/`431`, TCP-листенер и TLS-handshake на самоподписанном
   сертификате (ключ генерируется в тесте, в дерево не попадает). Пакет — 41
   интеграционный + доктест; clippy `--all-targets -- -D warnings` чист.
4. `Cargo.lock`: `rustls` уже был в lock, добавлен `rcgen` с зависимостями;
   `.github` и пин `269f4327` не менялись.

**Двадцать девятый (2026-12-13, в том же PR #3937).** Клиентская половина
кабинетного endpoint:

1. `crates/collab-client/src/cabinet.rs` (native, `cfg(not(wasm32))`): `Cabinet`
   над `http://host[:port][/prefix]` и сервисным токеном кабинета строит
   `POST /v1/sessions/{id}/join-token` (`request_head`), диалит plain-листенер
   (`join_token`, таймауты 5 с, ответ не больше 16 KiB) и разбирает
   `{token,expiresAt}` / `{error}` (`JoinTicket::parse`). `JoinTicket::auth`
   отдаёт тот же `Auth`, что шлёт сокет, и отказывает `Expired` до диала;
   `now_ms` — часы `expiresAt`.
2. Идентичность не теряется: `Token` и `JoinTicket` в `Debug` — `<redacted>`,
   ошибки несут статус и фразу кабинета, но не токен; сессия и токен
   проверяются как один path-сегмент/header до форматирования; `https://`,
   userinfo и query — `Url`, а не тихий dial.
3. `apps/cadcraft/src/live.rs`: с `CADCRAFT_CABINET_URL` +
   `CADCRAFT_CABINET_TOKEN` каждый диал минтит свежий тикет
   (`CADCRAFT_LIVE_SESSION`, по умолчанию имя комнаты) и входит с ним;
   `CADCRAFT_LIVE_TOKEN` остаётся путём предвыданного токена. Одинокая
   переменная кабинета — ошибка конфигурации в статусе, а не тихий одиночный
   режим.
4. Тесты `collab-client/tests/it/cabinet.rs` (8): голова запроса с Bearer и
   сессией, тикет как `Auth`, `Expired` и редактирование в `Debug`, `403` с
   фразой кабинета, битый/`500` ответ, `https`/чужой сегмент/CRLF, префикс
   пути, недоступный порт. Пакет — 61 интеграционный + доктест; clippy
   `--all-targets -- -D warnings` чист. `.github`, пин `269f4327` и
   `Cargo.lock` не менялись.

**Тридцатый (2026-12-13, в том же PR #3937).** Метрики и лимиты (TASK §7):

1. `crates/collab-server/src/metrics.rs`: `Counters` (атомики) и `Metrics`
   (снимок) с рендером Prometheus text 0.0.4 —
   `cadcraft_relay_commands_accepted_total`/`commands_refused_total`,
   `journal_bytes`, `sessions`, `peers`, `store_torn_tail_total`,
   `store_changed_total`, `tickets_refused_total`, `frames_refused_total`,
   `connections_refused_total`. Ни содержимого чертежа, ни токенов в теле нет;
   `MAX_FRAME_BYTES` = 16 MiB, как лимит сообщения сокета.
2. `endpoint.rs`: `GET /metrics` на том же листенере, до WS-upgrade и без
   токена, — трейт `Cabinet::metrics` по умолчанию отдаёт нули. `Listener` и
   `TlsListener` получают `metered(...)` c `Counters` и `Limits`: соединение
   сверх `max_connections` читает голову и получает `503`, счётчик
   `connections_refused_total` растёт; отказ join-token (`401`/`403`)
   считается в `serve_metered`. `peers` — соединения в обслуживании (guard).
3. `LiveRelay::metered`: `submit` считает команду ровно один раз (accepted или
   refused), кадр больше `MAX_FRAME_BYTES` отказывается до комнаты и считается
   в `frames_refused_total`; `join`/`leave` двигают `sessions` (resume не
   считается дважды). `FileJournal::open_metered`: `journal_bytes` —
   durable-длина файла, `store_refused` раскладывает `TornTail`/`Changed` по
   своим счётчикам; `read`/`append` считают через ту же обёртку.
4. Тесты: `tests/it/metrics.rs` (3 — два клиента и счётчики команд, кадр сверх
   лимита, отказы store по видам и байты журнала), `cabinet.rs` +2 (`/metrics`
   без токена; отказ тикета и `503` по лимиту соединений видны в счётчиках).
   Пакет — 46 интеграционных + 3 доктеста; clippy чист, fmt чист. `.github`,
   пин `269f4327` и `Cargo.lock` не менялись.

**Тридцать первый (2026-12-13, в том же PR #3937).** Снапшот комнаты и
компакция журнала (TASK §7):

1. `crates/collab-server/src/store.rs`: `StoredSnapshot` (`CADCSNP1`: версия,
   durable sequence, байты формата хоста) — sidecar рядом с журналом;
   `FileJournal::{write_snapshot, read_snapshot, compact}`. `compact` декодирует
   конверты, дропает записи ≤ версии снапшота, требует первый оставшийся
   sequence = version+1 (`SnapshotGap`), пишет временный файл, `fsync` и
   `rename`; рваный/чужой журнал — прежние `TornTail`/`Changed`.
2. `Retention { max_bytes, max_versions }` — байтовый потолок и TTL в версиях;
   `compaction::{compact, retain}` берут `LiveRelay::checkpoint()` (чертёж +
   версия + durable seq), пишут снапшот и усекают журнал; `retain` срабатывает
   только при превышении.
3. `LiveRelay`: `checkpoint`, `replay(after)`, `join_with_snapshot`; `RoomJournal`
   нумерует общий релей от 1 на `base` снапшота и пишет абсолютный sequence;
   `restore` поднимает комнату из снапшота и хвоста; `sequence()` — base +
   durable tail. Клиент позади compacted floor получает снапшот и хвост фреймов;
   обычный `join` остаётся отказом «возьми снапшот».
4. Метрики: `cadcraft_relay_compactions_total`, `cadcraft_relay_journal_versions`.
   Тесты `tests/it/snapshot.rs` (4): join снапшот+хвост = полный журнал;
   компакция сохраняет хвост; рестарт из TTL-усечённого стора даёт ту же
   версию; байтовый лимит запускает компакцию. Пакет — 50 интеграционных + 3
   доктеста; clippy и fmt чисты. `.github`, пин `269f4327` и `Cargo.lock` не
   менялись.

**Тридцать второй (2026-12-13, в том же PR #3937).** Большой чертёж (TASK §7):
пространственный индекс, страницы видимой области и лимит одной операции:

1. `crates/collab/src/spatial.rs` — `VisibleAreaIndex` по одному пространству:
   рамки сущностей через `entity_bounds_cached` с одним block-cache на
   построение, равномерная сетка на ~256 ячеек по большей стороне чертежа.
   `page(area, after, cap)` отдаёт `VisibleAreaPage { handles, matches, next }`:
   кандидатов в порядке отрисовки, курсор — число уже выданных; дублей нет.
   Луч/прямая (рамки нет) и слишком широкая рамка — кандидаты каждого запроса,
   а не выпадают. Неизвестный лист — пустой индекс.
2. `crates/collab-server` — `Room::visible_area(space, area, after, cap)` с
   кэшем индекса на `(пространство, версия)`: одна панель измеряется один раз,
   любая команда меняет версию и перестраивает индекс; страница несёт версию,
   так что старый курсор не продолжается через новый порядок отрисовки.
   `LiveRelay::visible_area` отдаёт ту же страницу хосту; сообщение запроса —
   у хоста, как чанки снапшота, общий контракт не менялся.
3. Лимит одной операции: `RoomLimits { max_entities_per_operation }` (100 000
   по умолчанию — 12-тысячный набор §8 проходит) и `Room::with_limits`.
   `Room::submit` снимает копию чертежа до исполнителя (store клонирует
   указатели чанков) и, если набор создаёт/заменяет/удаляет больше сущностей
   (включая объекты `BlockCreate`), возвращает чертёж и отвечает
   `RefusalReason::TooLarge { entities, limit }`: версия, журнал и retry-окно
   не двигаются, а повтор с тем же id может пройти меньшим набором.
4. Тесты: `collab` +3 (страницы одного кластера без второго и без повторов;
   пустая область и исчерпанный курсор; луч и paper space), `collab-server`
   `tests/it/visible.rs` (3 — 6 000 линий пачками 256 в порядке отрисовки,
   изменение двигает версию и сбрасывает курсор, релей отдаёт ту же страницу) и
   `main.rs` +1 (набор на лимите проходит, сверх — `TooLarge`, чертёж, версия и
   окно на месте). Пакет — 54 интеграционных + 3 доктеста; clippy и fmt чисты.
   `.github`, пин `269f4327` и `Cargo.lock` не менялись.

**Тридцать третий (2026-12-13, в том же PR #3937).** Предупреждение о
неподдерживаемых сущностях (TASK §6):

1. `crates/doc/src/unsupported.rs`: `Unsupported { types, proxies, records, notes }`
   — что чтение файла не положило в модель: типы сущностей и объектов, которые
   CADCraft не моделирует (сырые записи `EntityKind::Unknown`; прокси отдельным
   счётчиком, включая `ACAD_PROXY_OBJECT` из OBJECTS), отвергнутые записи по
   секциям и `read_notes`. `Drawing::unsupported()` собирает список из модели,
   поэтому change set с сырой записью учитывается сразу, а `Drawing` не получил
   нового поля (и не разошёлся со старым в сравнениях); `message()`/`lines()` —
   одна строка статуса и строки панели. `dxf_read::read` документирует, что
   отдаёт его результат.
2. Комната и реплика: `Room::unsupported()`/`LiveRelay::unsupported()`
   (`collab-server`) и `LiveRoom::unsupported()` (`collab-client`) — join,
   снапшот и коммит несут тот же список. Коммит: `CommitPlan.unsupported` в
   плане DXF и checkpoint и `CommitPlan::warning()`, объединяющий его с
   `not_saved`; `may_publish` не менялся — DXF пишет сырые записи обратно, и
   предупреждение не блокирует публикацию (ADR-0009 остаётся за `not_saved`).
3. Приложение (`ui-egui`, feature `collab`): `Collab` кэширует список на
   join/resume/resync и на каждый применённый change set; окно Participants
   показывает строки, `CadApp::start_live`/`resume_live`/`resync_live` ставят
   строку в статус, `live_unsupported()` отдаёт её хосту. Права участника не
   трогаются: `can_edit` тот же, правка идёт дальше.
4. Тесты: `doc` +3, `collab-client` +1 (join с сырой записью предупреждает и
   публикует правку), `collab-commit` +2 (unit; integration `unsupported.rs` —
   фикстура DXF с `ACAD_PROXY_ENTITY`: чтение, комната, join и commit-план
   называют прокси, `may_publish` = true), `ui-egui` +1. Пакеты и fmt зелёные;
   clippy `--all-targets -- -D warnings` чист. `.github`, пин `269f4327` и
   `Cargo.lock` не менялись.

**Тридцать четвёртый (2026-12-13, в том же PR #3937).** Per-user undo в общей
сессии:

1. `crates/collab-client/src/history.rs`: `LiveHistory` хранит шаги участника как
   change set'ы. `record(before, after, forward, renames)` вызывается на
   принятом `submit` и считает inverse через `diff_all(after, before)` с
   обращёнными `TableRenames` (цепочка `a→b` читается как `b→a`); `undo`/`redo`
   накладывают inverse/forward на текущий чертёж через `apply`, поэтому чужая
   правка, сделанная после шага, остаётся, а шаг, чьи объекты пир удалил или
   заменил, отбрасывается, и пробуется следующий. `replaying` не даёт записать
   публикацию собственного undo/redo новым шагом и узнаёт её по чертежу, а не
   по change set (id табличной записи у локального inverse и сессионного diff
   могут быть разными); новый шаг чистит redo.
2. `LiveRoom` (`crates/collab-client/src/room.rs`): поле `history`, запись на
   принятом `submit`, `undo`/`redo`/`undo_len`/`redo_len`/`history`. Reconnect
   несёт историю через `Resume { drawing, version, session, history }`; `resync`
   её сохраняет. В истории только собственные публикации окна (по актору):
   чужие change set'ы приходят через `Tick.applied` и её не трогают.
3. Приложение (`ui-egui`, feature `collab`): `Collab::undo`/`redo`;
   `CadApp::live_undo` сначала публикует непубликованные правки (`pump`), затем
   накладывает шаг и адоптирует результат; `run`/`start`/`cmdline_or`
   перехватывают `u`/`undo`/`redo`/`mredo` при включённой сессии и праве
   редактора, viewer идёт прежним отказом. `DocState::adopt_live` по-прежнему
   чистит snapshot-историю (она описывала старую копию); per-user undo живёт в
   адаптере.
4. Тесты `collab-client/tests/it/room.rs` +4: Ann/Bob — чужая правка не трогает
   undo Ann, её undo удаляет только её точку, redo возвращает; undo после
   reconnect; redo и очистка redo новой правкой; undo нового слоя (другой
   record id) не становится новым шагом. `MockRelay` получил `advance_ms`
   (истечение scope-lock). Пакет — 66 интеграционных + doctest;
   clippy `--all-targets -- -D warnings` и fmt чисты. `.github`, пин `269f4327`
   и `Cargo.lock` не менялись.

**Тридцать пятый (2026-12-13, в том же PR #3937).** Курсор и выделение в
presence:

1. `crates/collab-client/src/presence.rs`: `Place` (вкладка, слой, `cursor` в
   мировых координатах) и `Selection` (вкладка + handles таблицы чертежа) —
   полезная нагрузка контрактных видов `cursor`/`selection`;
   `place_payload`/`selection_payload` (handles сортируются и уникализуются, так
   что тот же набор — те же байты, и повтор не идёт в сеть); `participants()`
   сводит виды в строку на окно (выделение декодируется первым, место — вторым,
   чтобы вкладка и слой были от курсора; неизвестный вид пропускается).
   `Participant.selection: Vec<Handle>`.
2. `LiveRoom`: `announce_place`/`announce_selection` поверх существующего
   `announce` (дедуп по виду и байтам), `leave` чистит и присутствие, и
   последние значения. `RoomError::Presence` — ошибка кодирования.
3. `ui-egui` (feature `collab`): `CadApp::live_tick` публикует курсор с канвы
   (`CanvasState.pointer` — мировая точка под указателем) и выделение
   `Session::selection()`; `Collab::publish_place` держит presence-такт 200 мс и
   не шлёт покоящийся указатель, `publish_selection` — новый вид.
   `paint_peers` рисует кольцо с именем и пунктирную подсветку чужих handles в
   цвете участника, только в его вкладке; в MSPACE подсветка пропускается.
   `Collab::stop` и `CadApp::shutdown_shared_session` (вызов в `on_exit`)
   отправляют leave, чтобы выход убрал курсор у пиров.
4. `DocState::adopt_live` сохраняет выделение по handle, если объект пережил
   чужую правку (раньше чистил всё). Тесты: `collab-client` +2 (курсор и
   выделение у второго, leave убирает, viewer публикует presence и не пишет),
   unit +2 (сводка видов, стабильная кодировка); `engine` +0 (тест adopt
   расширен); `ui-egui` +2 (канва рисует имя/кольцо/подсветку, чужая вкладка не
   рисуется). `.github`, пин `269f4327` и `Cargo.lock` не менялись.

**Тридцать шестой (2026-12-13, в том же PR #3937).** Оба списка ADR-0009 в
job и ответе кабинета:

1. `crates/collab-commit/src/cabinet.rs`: `CommitLists { not_saved, unsupported }`
   из `CommitPlan` с общим `warning()` (сначала неподмоделированные объекты,
   затем форматные потери); `CommitPlan::warning` делегирует ему, поэтому
   план, job и ответ говорят одно и то же. `cadcraft_doc::Unsupported`
   получил `Serialize`/`Deserialize` (поля без переименований).
2. `Publication` несёт `#[serde(flatten)] lists`: на проводе `notSaved` и
   `unsupported` рядом с `fileId`/`sha256`/`version`/`expectedVersion`; пустые
   списки не сериализуются. `bytes` и `sha256` по-прежнему считаются из плана,
   `may_publish` не менялся.
3. `Answer::{Saved, Conflict, Refused}` несут те же списки; конструкторы
   `saved`/`conflict`/`refused`, чтение — `lists()`/`warning()`. Отказ называет
   потери, которые кабинет записал в аудит, хотя версия не опубликована;
   конфликт оставляет предупреждение копии, которую сохраняет пользователь.
4. Тесты: unit 6 в `cabinet.rs` (job с обоими списками не трогает байты,
   пустые списки не едут, все три ответа несут `lists`, warning совпадает с
   планом) и integration `tests/it/publication.rs` +2 — прокси
   `ACAD_PROXY_ENTITY` и форматная потеря `MLINE` в одном плане: JSON job,
   digest, warning отказа; чистый план публикуется без списков. Пакеты, fmt и
   clippy зелёные; `.github`, пин `83724dbd` и `Cargo.lock` не менялись.

**Тридцать седьмой (2026-12-14, в том же PR #3937).** Браузерная половина и
приёмка в реальном браузере:

1. `collab-client`: `LiveLinkError::pending()`/`is_pending()` и
   `RoomError::Pending`; `LiveClient::link_pending`; `room_error` отдаёт
   ожидание вместо мёртвой ссылки. `ui-egui`: `Collab::join_pending`,
   `pump` держит `Pending` без `resume_needed`, `CadApp::live_join_pending`.
   Тест `room::a_join_and_a_beat_wait_for_an_answer_the_host_has_not_received_yet`
   и `ui-egui` `a_browser_join_and_beat_wait...` падают без маппинга.
2. `apps/cadcraft-web`: `room_url.rs` (`?room=&live=&token=&actor=&role=&cabinet=`),
   `live.rs` (`BrowserLink` над `web_sys::WebSocket`: auth первым кадром,
   один вызов в полёте на байты вызова, ответ из очереди на ретрай, один
   новый сокет на обрыв), `commit.rs` (Save → `plan_checkpoint` +
   `Publication` через fetch), `main.rs` (join/pump/resume, `?cabinet=`
   выбирает доставляющий хук один раз — `set_deliver` это `OnceLock`).
   `collab.inspect` в control API (роль, статус, версия, участники с
   курсором и выделением) и строка в `docs/control-protocol.md`.
3. `crates/collab-server`: `host.rs` + `src/main.rs` (бинарь
   `cadcraft-relay`): RFC 6455 handshake, WS-фреймы, `ClientMsg`/`ServerMsg`,
   диспетчер `LiveCall`→`LiveRelay`, роль из токена `edit.<sub>`/`view.<sub>`,
   `/healthz`, `/close` (обрыв сокетов для reconnect-теста), gated на wasm.
   Тест `tests/it/host.rs` — публикация, tail, viewer `ReadOnly`, presence.
4. `apps/cadcraft-web/tests/browser/acceptance.mjs`: две страницы одного
   `?room=` в headless Chromium (SwiftShader) против собранного release-бандла
   с `--features collab` и `cadcraft-relay`; 13/13 проверок (см. STATUS
   §5.51), скриншоты и summary — в `.craft/artifacts/cadcraft/20261214/`.

**Вне инкремента.** Бамп `craft-ui` до presence-бара, замена пина #716, кадр
снапшота в wire, ответ кабинета на commit страницы.

**Дальше.** Пины стоят на merge-коммите `83724dbd` форка; переезд на
`storytold/craft-libs` — после мержа #8139/#8201/#345.



