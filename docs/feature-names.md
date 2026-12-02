# Feature naming

ArtCraft apps use descriptive names for their own features. Product names used to describe compatibility, file formats, attribution or external software remain accurate.

## Naming map

Express Tools → Additional Tools. This is a descriptive naming cleanup, not a determination that the old phrase is a registered trademark.

## Compatibility boundary

Command IDs, aliases, prompts, drawing data, DXF/DWG identifiers and interoperability references are unchanged. No assets, attribution, dependencies or rendering behavior change.

## Localization and verification

Each shipped non-English interface catalog includes the new labels. Regression tests cover the labels and stable command identities.

## Regression coverage

The standard-library-only `display_names` integration tests scan production Rust string literals for the retired display names and preserve explicit compatibility exceptions. They also test identifier, comment and raw-string handling. These focused checks do not replace application or visual testing.

## Image Position Lock

Checked 2026-12-01. The command label "Image Position Lock" and the menu labels "Lock Position" and
"Unlock Position" say what the feature does in ordinary words.

- US register (tmsearch.uspto.gov), wordmark phrase search: no result for "image position lock",
  "position lock", "lock position", "image position", "positionlock", "lockposition" or
  "imagepositionlock". "image lock": three marks, none active. "imagelock": seven marks; the one
  active mark covers metal locks and padlocks.
- Autodesk in the same register (owner search, 400 of 416 records read): no mark names an image or
  position lock. Autodesk's own trademark page needs a browser and was not read.
- Unrelated products that use the words for their own feature:
  [Canva](https://www.canva.com/help/lock-and-unlock-elements/) ("Lock position only"),
  [Easil](https://support.easil.com/locking-and-unlocking-elements-position/) (locking an
  element's position),
  [Storyboard That](https://help.storyboardthat.com/edit-images/lock-position) ("Lock Position"),
  [GIMP](https://developer.gimp.org/core/specifications/locks/) ("Lock position").
- Not searched: TMview (it refused the automated request), EUIPO eSearch and the WIPO Global Brand
  Database. Finding nothing does not mean a name is free.

Decision: keep the descriptive name.
