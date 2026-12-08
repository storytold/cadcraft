# План адаптера CADCraft к контрактам RFC-0020

App-local протокол закрыт (ADR-0021 §3): #2934–#2938 закрыты как superseded
RFC-0020; открыт один PR из форка — #3937 (`feat/collab-adapter-cadcraft`,
ещё не влит). Ветка `collab/2938-threads` (`f1119912`) остаётся в
`copoka/cadcraft` источником для адаптера. Эта страница — её инвентарь: что
каждый модуль становится под контрактами, какие шесть поверхностей адаптер
обязан закрыть и что несут инкременты #3937.

## Что держит ветка

| модуль | строк | роль под RFC-0020 |
|---|---|---|
| `crates/collab` | 4 417 | Change set (`EntityCreate/Replace/Delete/Order`, table/layout с каскадами и tombstone, block definition целиком), `apply`, `diff`/`diff_all`, `TableRegistry`, `OpContext`, `Presence`, конверт `message.rs`, wire `Op/Applied/Reject/Outcome`, парсер команд (2 503). Ядро без cmdline — около 900. |
| `crates/collab-server` | 4 872 | `Room` — авторитетная половина session-контракта: версия, дедуп `opId`, structural на актуальной `baseVersion`, per-user undo, журнал, checkpoint и снапшот DXF вне блокировки, `cabinet.rs` (commit), `auth` (HS256), `policy` (роль, deny-list, лимиты), `presence` (TTL 30 с), `net` (WebSocket). |
| `crates/collab-client` | 1 788 | Реплика: порядок версий, `Gap`, resync, outbox; `driver` — транспортно-независимый автомат; `ws` и web-wasm транспорты. |
| `crates/ui-egui/src/collab.rs` | 1 267 | Feature flag, индикатор `synced`/`pending`/`offline`/`error`, окно участников, курсоры presence, гейт viewer, `save` → commit комнаты, `undo`/`redo` → серверные сообщения. |
| `crates/ui-egui/tests/collab_cmdline.rs` | 1 767 | Сценарии с двумя/тремя клиентами — заготовка conformance-набора. |
| `apps/cadcraft-web` | 1 273 | Host-bridge: `cadcraft:session`, `cadcraft:commit`/`cadcraft:committed`; таб `craft_web_host` запинен на голову незалитого #716. |
| `docs/collab` | 1 339 | `rfc.md`, `study.md`, `options.md`, `deployment.md`; сценарии приёмки — `rfc.md` §11. |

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

3. **Texts.** Сейчас текстового пути нет: `text`/`mtext` создают сущность
   целиком, правка — `EntityReplace`, undo хранит образы чертежа. RFC-0020
   уводит текст на lock-free путь `Texts`; пробел — адресация `(handle, поле)`,
   CRDT и возврат потерянного текста. План: поля `Text`/`MText`/`ATTDEF`/
   `ATTRIB`/override размера, кадры непрозрачны, оболочка остаётся на
   упорядоченном пути, геометрическое удаление выигрывает, текст возвращается
   копией. В первый инкремент не входит: общего `Texts` API нет, #345 — оракул.

4. **Модель DXF/DWG.** `Drawing` покрывает header, `foreign` (сырые объекты
   файла), слои/типы линий/стили, блоки, model space и layouts, активный layout,
   виды, VPORTS, UCS, состояния слоёв, группы, таблицы печати, constraints,
   масштабы. Change set закрывает сущности одного пространства и порядок
   отрисовки, записи Layer/Layout/Block (создание, переименование, правка
   свойств, объекты нового макета), определение блока целиком, переменные
   header (кроме вида, производных значений, `HANDSEED` и текущих настроек
   участника), активный layout; с седьмого инкремента — записи Linetype и
   TextStyle, с восьмого — DimStyle, MLeaderStyle и TableStyle: создание,
   переименование со ссылками, правка свойств и удаление. Не закрывает
   constraints, группы и таблицы печати (следующие записи того же механизма).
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
   комнаты, повтор той же версии отвечается из памяти. Пробел — словарь:
   локальные `CabinetConfig`/`Published` вместо влитого `craft_cloud`
   (`Entry::etag`/`writable`, `Event::Saved`, `Fault::Conflict`). Это маппинг,
   а не второй протокол; endpoint кабинета — вне репозитория (`deployment.md`,
   дыра P0).

6. **Роли.** JWT HS256 → `sub`; `Role::{Owner,Editor,Viewer}`; сервер
   подставляет роль в presence и отказывает viewer'у в `policy` до движка (гейт
   UI — вежливость, не гейт); deny-list файловых/UI/скриптовых команд; лимиты
   1 MiB / 5 000 объектов / 8 участников. Пробелы: `may_close` есть у роли, но
   сообщения закрытия комнаты в конверте нет; JWT с обязательным `exp`
   проверяется на handshake, отозванный токен открытый сокет не выбивает.

## Состояние контрактов (2026-12-07)

- `craft-libs#160` (cloud contracts) влит 2026-11-17 (`fd7232d7`):
  `Event::Saved`, `Fault::Conflict`, `Entry::etag`/`writable`, presence-контрол
  в `craft-ui`. `main` CADCraft пинит `craft-libs` на `8678a116`; подключение
  #160 — отдельный коммит-бамп, не часть адаптера.
- Контрактного PR RFC-0020 (session/presence/Texts) нет. `#128` — ядро
  CraftHub §2.15, не live-сессия; `#345` (`craft-crdt`) — оракул
  дифференциального набора; `#716` (web-host) открыт, его пин в
  `apps/cadcraft-web` — исключение ADR-0016 §3, в адаптер не переносится;
  `#2108` — статусы хоста, индикатор остаётся в приложении до мержа.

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

**Вне инкремента.** `Texts` (ждёт общего API и вердикта по #345), scope-locks,
бамп `craft-ui` до presence-бара, замена пина #716, маппинг кабинета на
`craft_cloud`, `Room`/`net`, wire-формат и сокет (реализация линии — в хосте
или в потоке сокета).

**Дальше.** impl общих session/presence трейтов — когда появится контрактный
PR RFC-0020; маппинг кабинета на `craft_cloud`; `Room`/`net`; constraints и
таблицы печати тем же механизмом; `Texts` — после вердикта по `craft-crdt`
#345.
