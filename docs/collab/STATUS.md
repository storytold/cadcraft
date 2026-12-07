# CADCraft — состояние проекта

Раздел 5 — хронология (новое сверху). Один датированный раздел на проход, ≤30 строк.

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
   `ui-egui --features collab`, затем `cargo xtask ci`.
2. `impl Transport` для сокета и host-bridge — только реализация трейта,
   драйвер и сессия не меняются.
3. Маппинг кабинета на `craft_cloud` (`Entry::etag`/`writable`,
   `Event::Saved`, `Fault::Conflict`), затем `Room`/`net` из
   `collab/2938-threads`.
4. impl общих session/presence трейтов — когда появится контрактный PR
   RFC-0020; `Texts` — после вердикта по `craft-crdt` #345.
5. Ядро `diff`: правки свойств слоя/лейаута, порядок cross-space переносов,
   layer-merge и `moves` (остальные находки CodeRabbit 20:35Z) — отдельный
   инкремент с conformance-тестами, не смешивать с транспортом.
