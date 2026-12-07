# CADCraft — состояние проекта

Раздел 5 — хронология (новое сверху). Один датированный раздел на проход, ≤30 строк.

## 5.1 — 2026-12-07 — адаптер RFC-0020: ядро, commit, драйвер, транспортный шов

- Ветка `feat/collab-adapter-cadcraft` от `1ed59388` (PR #3937):
  `1872ea48` — ядро `crates/collab` (L2) и `crates/collab-commit` (L5) с
  `docs/collab/adapters.md`, 14 conformance-тестов; `513ac80d` — драйвер
  `crates/collab-client` (L3), feature `collab` в `cadcraft-ui-egui` и apps,
  8 тестов, шаг `collab` в `xtask ci`.
- `513ac80d`: `Driver` держит версии, outbox непрозрачных id, `Gap`→resync,
  `Repeated`, `Rejected`, `Poisoned`; приём — `(version, &[Change])`, не
  байты. Слова кабинета `synced`/`pending`/`offline`/`error`, по умолчанию
  feature выключена.
- Инкремент 3 (коммит `f95fac86` поверх `513ac80d`): `Transport` —
  `send(id, payload)`, `deliver(version, changes, request)`, `take`;
  `Loopback` — оба конца линии в одном процессе (`requests`/`answer`,
  `close`/`reopen`); `Session` —
  `submit`/`poll`/`refuse`/`reconnect`/`resync`, повтор outbox в порядке
  отправки, снапшот после gap и `Poisoned`. Wire-формат и сокет не входят:
  сокет встаёт как `impl Transport`.
- Коммиты инкремента 3: `f95fac86` (код шва), `b5800030` (docs),
  `d701080b` (имя крейта); голова ветки — `git log -1`.
- Дрейф `origin/main` `9b787dab`: `git merge-tree --write-tree` rc 0; база PR
  остаётся `1ed59388`, потому что пуш ветки от текущего `origin/main` форк
  отклоняет без scope `workflow` (`.github/workflows/cache-prune.yml`).
- Гейты не прогонялись: `agents` — `Permission denied` (нет
  `~/.ssh/id_craft_build`, пароль отклонён). `cargo test -p cadcraft-collab
  -p cadcraft-collab-client -p cadcraft-collab-commit`, `cargo test -p
  cadcraft-ui-egui --features collab` и `xtask ci` — пункт очереди; зелёным
  не считается. `.github` не менялся.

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
