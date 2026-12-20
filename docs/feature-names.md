# Feature naming

ArtCraft apps use descriptive names for their own features. Product names used to describe compatibility, file formats, attribution or external software remain accurate.

## Naming map

**Dimension → Audit** reuses existing menu labels. The window title
**Check Dimension Text** (`dimaudit`, 2026-12-20) describes the action
in our own words. A search of public Autodesk material and indexed USPTO, EUIPO and WIPO
pages found no distinctive product name for this wording. The registry searches were
limited to indexed pages and do not establish clearance.

Express Tools → Additional Tools. This is a descriptive naming cleanup, not a determination that the old phrase is a registered trademark.

## Compatibility boundary

Command IDs, aliases, prompts, drawing data, DXF/DWG identifiers and interoperability references are unchanged. No assets, attribution, dependencies or rendering behavior change.

## Localization and verification

Each shipped non-English interface catalog includes the new labels. Regression tests cover the labels and stable command identities.

## Regression coverage

The standard-library-only `display_names` integration tests scan production Rust string literals for the retired display names and preserve explicit compatibility exceptions. They also test identifier, comment and raw-string handling. These focused checks do not replace application or visual testing.
